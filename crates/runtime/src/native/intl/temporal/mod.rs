//! docs/spec/runtime/globals.yaml, Temporal

mod ops;
mod record;
mod table;

use core::any::Any;

use icu::zones::Provider;
use temporal_rs::error::ErrorKind;
use temporal_rs::fields::ZonedDateTimeFields;
use temporal_rs::options::{Disambiguation, OffsetDisambiguation, Overflow, RelativeTo};
use temporal_rs::parsed_intermediates::{ParsedDate, ParsedDateTime, ParsedZonedDateTime};
use temporal_rs::partial::{PartialDate, PartialDateTime, PartialYearMonth, PartialZonedDateTime};
use temporal_rs::{
    Duration, Instant, PlainDate, PlainDateTime, PlainMonthDay, PlainTime, PlainYearMonth,
    TemporalError, TemporalResult, TimeZone, ZonedDateTime,
};

use self::record::{Record, calendar_of};
use self::table::{Get, Make, Op, Parse, ZONING};
use crate::native::{Call, Fault};
use crate::value::{Class, Context, Held, Lent, Text};

/// docs/spec/runtime/engine.yaml, Held
trait Object: Any {
    fn call<'c>(&self, op: Op, input: &Input<'_, 'c>) -> Result<Held<'c>, Fault>;

    fn get<'c>(&self, field: Get, ctx: &'c Context) -> Result<Held<'c>, Fault>;

    fn iso(&self) -> Result<Iso, Fault>;

    fn relative(&self) -> Option<RelativeTo> {
        None
    }
}

/// docs/spec/runtime/globals.yaml, Temporal
struct Input<'a, 'c> {
    ctx: &'c Context,
    other: Lent<'c>,
    relative: Lent<'c>,
    record: Record<'a, 'c>,
}

/// docs/spec/runtime/globals.yaml, Temporal; docs/spec/runtime/intl.yaml, Data
#[derive(Default)]
struct Iso {
    date: Option<PlainDate>,
    time: Option<PlainTime>,
    epoch: Option<i64>,
}

/// docs/spec/runtime/engine.yaml, Held
#[derive(Default)]
pub(crate) struct State {
    class: Class<Box<dyn Object>>,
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
    ctx.state().natives.intl.provider().map_err(super::fault)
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

fn offset_option(record: Record<'_, '_>, fallback: OffsetDisambiguation) -> OffsetDisambiguation {
    record.parsed("offsetOption").unwrap_or(fallback)
}

/// docs/spec/runtime/engine.yaml, Held
fn wrap(ctx: &Context, value: impl Object) -> Result<Held<'_>, Fault> {
    ctx.state()
        .natives
        .temporal
        .class
        .wrap(ctx, c"TemporalValue", Box::new(value))
}

/// docs/spec/runtime/engine.yaml, Held
fn held<'v>(object: &'v Held<'_>) -> Result<&'v (dyn Object + 'static), Fault> {
    object
        .ctx()
        .state()
        .natives
        .temporal
        .class
        .held(object)
        .map(|value| &**value)
        .ok_or_else(|| Fault::kind("not a Temporal value"))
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
    match kind {
        Make::Instant => wrap(ctx, Instant::try_new(record.nanoseconds()?)?),
        Make::Milliseconds => wrap(ctx, Instant::from_epoch_milliseconds(whole("ms") as i64)?),
        Make::ZonedDateTime => {
            let time_zone = TimeZone::try_from_identifier_str_with_provider(
                record.text("timeZone").as_ref().map_or_default(Text::str),
                provider(ctx)?,
            )?;
            wrap(
                ctx,
                ZonedDateTime::try_new_with_provider(
                    record.nanoseconds()?,
                    time_zone,
                    record.calendar()?,
                    provider(ctx)?,
                )?,
            )
        }
        Make::PlainDate => wrap(
            ctx,
            PlainDate::try_new(
                whole("year") as i32,
                whole("month") as u8,
                whole("day") as u8,
                record.calendar()?,
            )?,
        ),
        Make::PlainTime => wrap(
            ctx,
            PlainTime::try_new(
                whole("hour") as u8,
                whole("minute") as u8,
                whole("second") as u8,
                whole("millisecond") as u16,
                whole("microsecond") as u16,
                whole("nanosecond") as u16,
            )?,
        ),
        Make::PlainDateTime => wrap(
            ctx,
            PlainDateTime::try_new(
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
            )?,
        ),
        Make::PlainYearMonth => wrap(
            ctx,
            PlainYearMonth::new_with_overflow(
                whole("year") as i32,
                whole("month") as u8,
                Some(whole("day") as u8),
                record.calendar()?,
                Overflow::Reject,
            )?,
        ),
        Make::PlainMonthDay => wrap(
            ctx,
            PlainMonthDay::new_with_overflow(
                whole("month") as u8,
                whole("day") as u8,
                record.calendar()?,
                Overflow::Reject,
                Some(whole("year") as i32),
            )?,
        ),
        Make::Duration => wrap(ctx, record.duration()?),
        Make::PartialDuration => wrap(ctx, Duration::from_partial_duration(record.units())?),
        Make::DatePartial => wrap(
            ctx,
            PlainDate::from_partial(record.partial_date(overflow)?, Some(overflow))?,
        ),
        Make::MonthDayPartial => wrap(
            ctx,
            PlainMonthDay::from_partial(record.partial_date(overflow)?, Some(overflow))?,
        ),
        Make::YearMonthPartial => {
            let partial = PartialYearMonth {
                calendar_fields: record.year_month(overflow)?,
                calendar: record.calendar()?,
            };
            wrap(ctx, PlainYearMonth::from_partial(partial, Some(overflow))?)
        }
        Make::TimePartial => wrap(
            ctx,
            PlainTime::from_partial(record.time(overflow)?, Some(overflow))?,
        ),
        Make::DateTimePartial => {
            let partial = PartialDateTime {
                fields: record.date_time(overflow)?,
                calendar: record.calendar()?,
            };
            wrap(ctx, PlainDateTime::from_partial(partial, Some(overflow))?)
        }
        Make::ZonedPartial => {
            let partial = PartialZonedDateTime {
                fields: record.zoned(overflow)?,
                timezone: record.time_zone(ctx)?,
                calendar: record.calendar()?,
            };
            wrap(
                ctx,
                ZonedDateTime::from_partial_with_provider(
                    partial,
                    Some(overflow),
                    Some(record.option("disambiguation")),
                    Some(offset_option(record, OffsetDisambiguation::Reject)),
                    provider(ctx)?,
                )?,
            )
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
                    wrap(
                        ctx,
                        PlainDate::from_partial(partial, Some(Overflow::Constrain))?,
                    )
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
                    wrap(
                        ctx,
                        ZonedDateTime::from_partial_with_provider(
                            partial,
                            Some(Overflow::Constrain),
                            Some(Disambiguation::Compatible),
                            Some(OffsetDisambiguation::Reject),
                            provider(ctx)?,
                        )?,
                    )
                }
            }
        }
    }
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
    match kind {
        Parse::Instant => wrap(ctx, Instant::from_utf8(bytes)?),
        Parse::Duration => wrap(ctx, Duration::from_utf8(bytes)?),
        Parse::PlainTime => wrap(ctx, PlainTime::from_utf8(bytes)?),
        Parse::PlainDate => {
            let date = ParsedDate::from_utf8(bytes);
            parsed(ctx, check, date, PlainDate::from_parsed)
        }
        Parse::PlainDateTime => {
            let date_time = ParsedDateTime::from_utf8(bytes);
            parsed(ctx, check, date_time, PlainDateTime::from_parsed)
        }
        Parse::PlainYearMonth => {
            let date = ParsedDate::year_month_from_utf8(bytes);
            parsed(ctx, check, date, PlainYearMonth::from_parsed)
        }
        Parse::PlainMonthDay => {
            let date = ParsedDate::month_day_from_utf8(bytes);
            parsed(ctx, check, date, PlainMonthDay::from_parsed)
        }
        Parse::ZonedDateTime => {
            let zoned = ParsedZonedDateTime::from_utf8_with_provider(bytes, provider(ctx)?);
            parsed(ctx, check, zoned, |zoned| {
                Ok::<_, Fault>(ZonedDateTime::from_parsed_with_provider(
                    zoned,
                    record.option("disambiguation"),
                    offset_option(record, OffsetDisambiguation::Reject),
                    provider(ctx)?,
                )?)
            })
        }
        Parse::RelativeTo => match RelativeTo::try_from_str_with_provider(text, provider(ctx)?)? {
            RelativeTo::PlainDate(date) => wrap(ctx, date),
            RelativeTo::ZonedDateTime(zoned) => wrap(ctx, zoned),
        },
        Parse::TimeZone => {
            let provider = provider(ctx)?;
            let zone = TimeZone::try_from_str_with_provider(text, provider)?;
            identified(ctx, zone, provider)
        }
        Parse::TimeZoneIdentifier => {
            let provider = provider(ctx)?;
            let zone = TimeZone::try_from_identifier_str_with_provider(text, provider)?;
            identified(ctx, zone, provider)
        }
        Parse::Offset => {
            temporal_rs::UtcOffset::from_utf8(bytes)?;
            Ok(ctx.string(text)?)
        }
        Parse::Calendar => {
            let found = match temporal_rs::parsers::parse_allowed_calendar_formats(bytes) {
                Some([]) => Some(temporal_rs::Calendar::ISO),
                Some(inner) => std::str::from_utf8(inner).ok().and_then(calendar_of),
                None => calendar_of(text),
            };
            let id = found.map_or_default(|calendar| calendar.identifier());
            Ok(ctx.string(id)?)
        }
        Parse::CalendarName => {
            let id = calendar_of(&text.to_ascii_lowercase())
                .map_or_default(|calendar| calendar.identifier());
            Ok(ctx.string(id)?)
        }
    }
}

fn parsed<P, T: Object, E>(
    ctx: &Context,
    check: bool,
    parsed: TemporalResult<P>,
    from: impl FnOnce(P) -> Result<T, E>,
) -> Result<Held<'_>, Fault>
where
    Fault: From<E>,
{
    let parsed = parsed?;
    if check {
        return Ok(ctx.undefined());
    }
    wrap(ctx, from(parsed)?)
}

fn identified<'c>(
    ctx: &'c Context,
    zone: TimeZone,
    provider: &Provider,
) -> Result<Held<'c>, Fault> {
    let id = zone.identifier_with_provider(provider).unwrap_or_default();
    Ok(ctx.string(&id)?)
}

/// docs/spec/runtime/globals.yaml, Temporal
pub(crate) fn get<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let field = numbered(call, 1, Get::ALL, "no such Temporal field")?;
    let object = call.arg(0);
    held(&object)?.get(field, call.ctx)
}

/// docs/spec/runtime/globals.yaml, Temporal
pub(crate) fn call<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let op = numbered(call, 0, Op::ALL, "no such Temporal operation")?;
    let call: &Call<'c> = call;
    let (object, other, relative) = (call.arg(1), call.arg(2), call.arg(3));
    let value = held(&object)?;
    let record = Record::read(call, 4, op.names()).unwrap_or_else(|| Record::empty(call));
    let input = Input {
        ctx: call.ctx,
        other,
        relative,
        record,
    };
    value.call(op, &input)
}

/// docs/spec/runtime/globals.yaml, Temporal; docs/spec/runtime/intl.yaml, Data
pub(crate) fn iso<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let object = call.arg(0);
    let ctx = call.ctx;
    let Iso { date, time, epoch } = held(&object)?.iso()?;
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
        year,
        month,
        day,
        f64::from(time.hour()),
        f64::from(time.minute()),
        f64::from(time.second()),
        f64::from(time.millisecond()),
        f64::from(time.microsecond()),
        f64::from(time.nanosecond()),
    ];
    #[expect(clippy::cast_precision_loss, reason = "V8 answers these as doubles")]
    let epoch = epoch.map(|epoch| epoch as f64);
    Ok(ctx.array(
        values
            .into_iter()
            .chain(epoch)
            .map(|value| ctx.number(value)),
    )?)
}
