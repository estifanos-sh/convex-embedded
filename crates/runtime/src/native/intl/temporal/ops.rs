//! docs/spec/runtime/globals.yaml, Temporal

use core::any::Any;
use core::cmp::Ordering;

use temporal_rs::options::{DisplayCalendar, OffsetDisambiguation, Overflow, RelativeTo, Unit};
use temporal_rs::provider::TransitionDirection;
use temporal_rs::{
    Duration, Instant, PlainDate, PlainDateTime, PlainMonthDay, PlainTime, PlainYearMonth,
    ZonedDateTime,
};

use super::table::{Get, Op};
use super::{Input, Iso, Object, held, offset_option, provider, wrap};
use crate::native::Fault;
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn not_duration() -> Fault {
    Fault::kind("not a Temporal.Duration")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn not_time() -> Fault {
    Fault::kind("not a Temporal.PlainTime")
}

/// docs/spec/runtime/engine.yaml, Held
fn peer<'v, T: Object>(value: &'v Held<'_>, refusal: fn() -> Fault) -> Result<&'v T, Fault> {
    let value: &'v (dyn Any + 'static) = held(value)?;
    value.downcast_ref().ok_or_else(refusal)
}

fn duration_of<'v>(value: &'v Held<'_>) -> Result<&'v Duration, Fault> {
    peer(value, not_duration)
}

fn time_of(value: &Held<'_>) -> Result<Option<PlainTime>, Fault> {
    if value.is_undefined() {
        return Ok(None);
    }
    peer(value, not_time).map(|time: &PlainTime| Some(*time))
}

fn relative_of(value: &Held<'_>) -> Result<Option<RelativeTo>, Fault> {
    if value.is_undefined() {
        return Ok(None);
    }
    Ok(held(value)?.relative())
}

fn order(ctx: &Context, ordering: Ordering) -> Held<'_> {
    ctx.number(f64::from(ordering as i8))
}

fn verdict(ctx: &Context, op: Op, ordering: Ordering, equal: bool) -> Held<'_> {
    if op == Op::Compare {
        order(ctx, ordering)
    } else {
        ctx.boolean(equal)
    }
}

/// docs/spec/runtime/globals.yaml, Temporal
fn ranked<'c, T: Object + PartialEq>(
    ctx: &'c Context,
    op: Op,
    ours: &T,
    other: &Held<'_>,
    by: fn(&T, &T) -> Ordering,
) -> Result<Held<'c>, Fault> {
    let theirs: &T = peer(other, unsupported)?;
    Ok(verdict(ctx, op, by(ours, theirs), ours == theirs))
}

fn text<'c>(ctx: &'c Context, text: &str) -> Result<Held<'c>, Fault> {
    Ok(ctx.string(text)?)
}

/// docs/spec/runtime/globals.yaml, Temporal
fn reference(text: &str) -> Result<Iso, Fault> {
    let date = text.split('[').next().unwrap_or_default();
    Ok(Iso {
        date: Some(PlainDate::from_utf8(date.as_bytes())?),
        ..Iso::default()
    })
}

macro_rules! calendared {
    ($value:expr, $object:expr, $class:ty) => {{
        let other: &$class = peer($object, unsupported)?;
        if $value.calendar() != other.calendar() {
            return Err(mismatched());
        }
        other
    }};
}

macro_rules! shift {
    ($ctx:ident, $op:ident, $value:ident.$add:ident | $subtract:ident($($argument:expr),+)) => {
        wrap(
            $ctx,
            if $op == Op::Add {
                $value.$add($($argument),+)?
            } else {
                $value.$subtract($($argument),+)?
            },
        )
    };
}

macro_rules! differ {
    ($ctx:ident, $op:ident, $record:expr, $value:ident.$until:ident | $since:ident($other:expr $(, $provider:expr)?)) => {{
        let other = $other;
        let settings = $record.difference()?;
        wrap(
            $ctx,
            if $op == Op::Until {
                $value.$until(other, settings $(, $provider)?)?
            } else {
                $value.$since(other, settings $(, $provider)?)?
            },
        )
    }};
}

macro_rules! with {
    ($record:expr, $fields:ident, $value:ident) => {{
        let record = $record;
        let overflow = record.option("overflow");
        $value.with(record.$fields(overflow)?, Some(overflow))?
    }};
}

/// docs/spec/runtime/globals.yaml, Temporal
macro_rules! dated {
    ($ctx:ident, $op:ident, $value:ident, $other:ident, $record:ident, $overflow:expr) => {
        match $op {
            Op::Add | Op::Subtract => shift!(
                $ctx,
                $op,
                $value.add | subtract(duration_of($other)?, $overflow)
            ),
            Op::Until | Op::Since => differ!(
                $ctx,
                $op,
                $record,
                $value.until | since(calendared!($value, $other, Self))
            ),
            Op::Compare | Op::Equals => ranked($ctx, $op, $value, $other, Self::compare_iso),
            _ => Err(unsupported()),
        }
    };
}

/// docs/spec/runtime/globals.yaml, Temporal
macro_rules! timed {
    ($ctx:ident, $op:ident, $value:ident, $other:ident, $record:ident) => {
        match $op {
            Op::Add | Op::Subtract => {
                shift!($ctx, $op, $value.add | subtract(duration_of($other)?))
            }
            Op::Until | Op::Since => differ!(
                $ctx,
                $op,
                $record,
                $value.until | since(peer($other, unsupported)?)
            ),
            Op::Round => wrap($ctx, $value.round($record.rounding()?)?),
            _ => Err(unsupported()),
        }
    };
}

impl Object for Instant {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault> {
        let (ctx, other, record) = (input.ctx, &input.other, input.record);
        match op {
            Op::Compare | Op::Equals => {
                let theirs = peer::<Self>(other, unsupported)?
                    .epoch_nanoseconds()
                    .as_i128();
                let ours = self.epoch_nanoseconds().as_i128();
                Ok(verdict(ctx, op, ours.cmp(&theirs), ours == theirs))
            }
            Op::ToString => text(
                ctx,
                &self.to_ixdtf_string_with_provider(
                    record.time_zone(ctx)?,
                    record.to_string_options(),
                    provider(ctx)?,
                )?,
            ),
            Op::ToZonedDateTimeIso => wrap(
                ctx,
                self.to_zoned_date_time_iso_with_provider(
                    record.required_time_zone(ctx)?,
                    provider(ctx)?,
                )?,
            ),
            _ => timed!(ctx, op, self, other, record),
        }
    }

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault> {
        Ok(match field {
            Get::EpochMilliseconds => wide(ctx, self.epoch_milliseconds()),
            Get::EpochNanoseconds => ctx.string(&self.epoch_nanoseconds().as_i128().to_string())?,
            _ => return Err(unknown()),
        })
    }

    fn iso(&self) -> Result<Iso, Fault> {
        Ok(Iso {
            epoch: Some(self.epoch_milliseconds()),
            ..Iso::default()
        })
    }
}

impl Object for ZonedDateTime {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault> {
        let (ctx, other, record) = (input.ctx, &input.other, input.record);
        match op {
            Op::Add | Op::Subtract => shift!(
                ctx,
                op,
                self.add_with_provider
                    | subtract_with_provider(
                        duration_of(other)?,
                        Some(record.option("overflow")),
                        provider(ctx)?
                    )
            ),
            Op::Until | Op::Since => differ!(
                ctx,
                op,
                record,
                self.until_with_provider
                    | since_with_provider(calendared!(self, other, Self), provider(ctx)?)
            ),
            Op::Round => wrap(
                ctx,
                self.round_with_provider(record.rounding()?, provider(ctx)?)?,
            ),
            Op::Compare => Ok(order(ctx, self.compare_instant(peer(other, unsupported)?))),
            Op::Equals => {
                let equal = self.equals_with_provider(peer(other, unsupported)?, provider(ctx)?)?;
                Ok(ctx.boolean(equal))
            }
            Op::With => {
                let overflow = record.option("overflow");
                let value = self.with_with_provider(
                    record.zoned(overflow)?,
                    Some(record.option("disambiguation")),
                    Some(offset_option(record, OffsetDisambiguation::Prefer)),
                    Some(overflow),
                    provider(ctx)?,
                )?;
                wrap(ctx, value)
            }
            Op::WithCalendar => wrap(ctx, self.with_calendar(record.calendar()?)),
            Op::WithTimeZone => wrap(
                ctx,
                self.with_time_zone_with_provider(record.required_time_zone(ctx)?, provider(ctx)?)?,
            ),
            Op::WithPlainTime => wrap(
                ctx,
                self.with_plain_time_and_provider(time_of(other)?, provider(ctx)?)?,
            ),
            Op::ToString => text(
                ctx,
                &self.to_ixdtf_string_with_provider(
                    record.option("offset"),
                    record.option("timeZoneName"),
                    record.option("calendarName"),
                    record.to_string_options(),
                    provider(ctx)?,
                )?,
            ),
            Op::StartOfDay => wrap(ctx, self.start_of_day_with_provider(provider(ctx)?)?),
            Op::Transition => {
                let direction = record
                    .parsed("direction")
                    .unwrap_or(TransitionDirection::Next);
                let next =
                    self.get_time_zone_transition_with_provider(direction, provider(ctx)?)?;
                next.map_or_else(|| Ok(ctx.null()), |next| wrap(ctx, next))
            }
            Op::ToInstant => wrap(ctx, self.to_instant()),
            Op::ToPlainDate => wrap(ctx, self.to_plain_date()),
            Op::ToPlainTime => wrap(ctx, self.to_plain_time()),
            Op::ToPlainDateTime => wrap(ctx, self.to_plain_date_time()),
            _ => Err(unsupported()),
        }
    }

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault> {
        Ok(match field {
            Get::TimeZoneId => {
                let id = self
                    .time_zone()
                    .identifier_with_provider(provider(ctx)?)
                    .unwrap_or_default();
                ctx.string(&id)?
            }
            Get::EpochMilliseconds => wide(ctx, self.epoch_milliseconds()),
            Get::EpochNanoseconds => ctx.string(&self.epoch_nanoseconds().as_i128().to_string())?,
            Get::HoursInDay => num(ctx, self.hours_in_day_with_provider(provider(ctx)?)?),
            Get::OffsetNanoseconds => wide(ctx, self.offset_nanoseconds()),
            Get::Offset => ctx.string(&self.offset())?,
            other => match time_field!(ctx, self, other) {
                Some(out) => out,
                None => date_field!(ctx, self, other),
            },
        })
    }

    fn iso(&self) -> Result<Iso, Fault> {
        Ok(Iso {
            date: Some(self.to_plain_date_time().to_plain_date()),
            time: Some(self.to_plain_time()),
            epoch: Some(self.epoch_milliseconds()),
        })
    }

    fn relative(&self) -> Option<RelativeTo> {
        Some(RelativeTo::ZonedDateTime(self.clone()))
    }
}

impl Object for PlainDate {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault> {
        let (ctx, other, record) = (input.ctx, &input.other, input.record);
        match op {
            Op::With => wrap(ctx, with!(record, date, self)),
            Op::WithCalendar => wrap(ctx, self.with_calendar(record.calendar()?)),
            Op::ToPlainDateTime => wrap(ctx, self.to_plain_date_time(time_of(other)?)?),
            Op::ToPlainYearMonth => wrap(ctx, self.to_plain_year_month()?),
            Op::ToPlainMonthDay => wrap(ctx, self.to_plain_month_day()?),
            Op::ToZonedDateTime => {
                let time = time_of(other)?;
                let zone = record.required_time_zone(ctx)?;
                let value = self.to_zoned_date_time_with_provider(zone, time, provider(ctx)?)?;
                wrap(ctx, value)
            }
            Op::ToString => text(ctx, &self.to_ixdtf_string(record.option("calendarName"))),
            _ => dated!(
                ctx,
                op,
                self,
                other,
                record,
                Some(record.option("overflow"))
            ),
        }
    }

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault> {
        Ok(date_field!(ctx, self, field))
    }

    fn iso(&self) -> Result<Iso, Fault> {
        Ok(Iso {
            date: Some(self.clone()),
            ..Iso::default()
        })
    }

    fn relative(&self) -> Option<RelativeTo> {
        Some(RelativeTo::PlainDate(self.clone()))
    }
}

impl Object for PlainTime {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault> {
        let (ctx, other, record) = (input.ctx, &input.other, input.record);
        match op {
            Op::Round => wrap(ctx, self.round(record.rounding()?)?),
            Op::Compare | Op::Equals => ranked(ctx, op, self, other, Self::cmp),
            Op::With => wrap(ctx, with!(record, time, self)),
            Op::ToString => text(ctx, &self.to_ixdtf_string(record.to_string_options())?),
            _ => timed!(ctx, op, self, other, record),
        }
    }

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault> {
        time_field!(ctx, self, field).ok_or_else(unknown)
    }

    fn iso(&self) -> Result<Iso, Fault> {
        Ok(Iso {
            time: Some(*self),
            ..Iso::default()
        })
    }
}

impl Object for PlainDateTime {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault> {
        let (ctx, other, record) = (input.ctx, &input.other, input.record);
        match op {
            Op::Round => wrap(ctx, self.round(record.rounding()?)?),
            Op::With => wrap(ctx, with!(record, date_time, self)),
            Op::WithCalendar => wrap(ctx, self.with_calendar(record.calendar()?)),
            Op::WithPlainTime => wrap(ctx, self.with_time(time_of(other)?)?),
            Op::ToZonedDateTime => {
                let zone = record.required_time_zone(ctx)?;
                let disambiguation = record.option("disambiguation");
                let value =
                    self.to_zoned_date_time_with_provider(zone, disambiguation, provider(ctx)?)?;
                wrap(ctx, value)
            }
            Op::ToPlainDate => wrap(ctx, self.to_plain_date()),
            Op::ToPlainTime => wrap(ctx, self.to_plain_time()),
            Op::ToString => {
                let options = record.to_string_options();
                text(
                    ctx,
                    &self.to_ixdtf_string(options, record.option("calendarName"))?,
                )
            }
            _ => dated!(
                ctx,
                op,
                self,
                other,
                record,
                Some(record.option("overflow"))
            ),
        }
    }

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault> {
        Ok(match time_field!(ctx, self, field) {
            Some(out) => out,
            None => date_field!(ctx, self, field),
        })
    }

    fn iso(&self) -> Result<Iso, Fault> {
        Ok(Iso {
            date: Some(self.to_plain_date()),
            time: Some(self.to_plain_time()),
            epoch: None,
        })
    }
}

impl Object for PlainYearMonth {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault> {
        let (ctx, other, record) = (input.ctx, &input.other, input.record);
        match op {
            Op::With => wrap(ctx, with!(record, year_month, self)),
            Op::ToPlainDate => wrap(
                ctx,
                self.to_plain_date(Some(record.date(Overflow::Constrain)?))?,
            ),
            Op::ToString => text(ctx, &self.to_ixdtf_string(record.option("calendarName"))),
            _ => dated!(ctx, op, self, other, record, record.option("overflow")),
        }
    }

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault> {
        Ok(calendar_field!(ctx, self, field))
    }

    fn iso(&self) -> Result<Iso, Fault> {
        reference(&self.to_ixdtf_string(DisplayCalendar::Always))
    }
}

impl Object for PlainMonthDay {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault> {
        let (ctx, other, record) = (input.ctx, &input.other, input.record);
        match op {
            Op::Equals => Ok(ctx.boolean(self == peer(other, unsupported)?)),
            Op::With => wrap(ctx, with!(record, date, self)),
            Op::ToPlainDate => wrap(
                ctx,
                self.to_plain_date(Some(record.date(Overflow::Constrain)?))?,
            ),
            Op::ToString => text(ctx, &self.to_ixdtf_string(record.option("calendarName"))),
            _ => Err(unsupported()),
        }
    }

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault> {
        Ok(match field {
            Get::CalendarId => ctx.string(self.calendar().identifier())?,
            Get::MonthCode => ctx.string(self.month_code().as_str())?,
            Get::Day => num(ctx, self.day()),
            _ => return Err(unknown()),
        })
    }

    fn iso(&self) -> Result<Iso, Fault> {
        reference(&self.to_ixdtf_string(DisplayCalendar::Always))
    }
}

impl Object for Duration {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault> {
        let (ctx, other, relative, record) =
            (input.ctx, &input.other, &input.relative, input.record);
        match op {
            Op::Add | Op::Subtract => {
                shift!(ctx, op, self.add | subtract(duration_of(other)?))
            }
            Op::Negated => wrap(ctx, self.negated()),
            Op::Abs => wrap(ctx, self.abs()),
            Op::Round => {
                let relative = relative_of(relative)?;
                let value =
                    self.round_with_provider(record.rounding()?, relative, provider(ctx)?)?;
                wrap(ctx, value)
            }
            Op::Total => {
                let relative = relative_of(relative)?;
                let unit = record.parsed("unit").unwrap_or(Unit::Nanosecond);
                let total = self.total_with_provider(unit, relative, provider(ctx)?)?;
                Ok(num(ctx, total.as_inner()))
            }
            Op::Compare => {
                let other = duration_of(other)?;
                let relative = relative_of(relative)?;
                let ordering = self.compare_with_provider(other, relative, provider(ctx)?)?;
                Ok(order(ctx, ordering))
            }
            Op::ToString => text(ctx, &self.as_temporal_string(record.to_string_options())?),
            _ => Err(unsupported()),
        }
    }

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault> {
        Ok(match field {
            Get::Years => wide(ctx, self.years()),
            Get::Months => wide(ctx, self.months()),
            Get::Weeks => wide(ctx, self.weeks()),
            Get::Days => wide(ctx, self.days()),
            Get::Hours => wide(ctx, self.hours()),
            Get::Minutes => wide(ctx, self.minutes()),
            Get::Seconds => wide(ctx, self.seconds()),
            Get::Milliseconds => wide(ctx, self.milliseconds()),
            Get::Microseconds => huge(ctx, self.microseconds()),
            Get::Nanoseconds => huge(ctx, self.nanoseconds()),
            Get::Sign => num(ctx, f64::from(self.sign() as i8)),
            Get::Blank => ctx.boolean(self.is_zero()),
            _ => return Err(unknown()),
        })
    }

    fn iso(&self) -> Result<Iso, Fault> {
        Err(unsupported())
    }
}
