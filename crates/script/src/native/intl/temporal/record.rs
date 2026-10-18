//! The records the shim hands the `Temporal` natives: its options, read as V8 reads them, and its
//! property bags' fields, already converted (`PrepareCalendarFields` in V8), regulated here as
//! V8's `DateRecord::Regulate` and `TimeRecord::Regulate` do.

use temporal_rs::fields::CalendarFields;
use temporal_rs::options::{
    DifferenceSettings, Disambiguation, DisplayCalendar, DisplayOffset, DisplayTimeZone,
    OffsetDisambiguation, Overflow, RoundingIncrement, RoundingMode, RoundingOptions,
    ToStringRoundingOptions, Unit,
};
use temporal_rs::parsers::Precision;
use temporal_rs::partial::PartialTime;
use temporal_rs::{Calendar, MonthCode, TemporalError, TimeZone, TinyAsciiStr, UtcOffset};
use value::{Object, Value};

use super::{fault, provider};
use crate::native::Fault;
use crate::sys::JSContext;

/// A record's fields.
pub(crate) struct Record<'a>(pub(crate) Option<&'a Object>);

impl<'a> Record<'a> {
    pub(crate) fn of(value: &'a Value) -> Self {
        match value {
            Value::Object(object) => Self(Some(object)),
            _ => Self(None),
        }
    }

    pub(crate) fn number(&self, name: &str) -> Option<f64> {
        match self.0?.get(name)? {
            Value::Float64(number) => Some(*number),
            #[expect(
                clippy::cast_precision_loss,
                reason = "an integer the shim wrote, within a double's range"
            )]
            Value::Int64(number) => Some(*number as f64),
            _ => None,
        }
    }

    pub(crate) fn text(&self, name: &str) -> Option<&'a str> {
        match self.0?.get(name)? {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    /// The `calendar` field, an identifier the shim resolved; ISO 8601 without one.
    pub(crate) fn calendar(&self) -> Result<Calendar, Fault> {
        match self.text("calendar") {
            Some(id) => calendar_of(id).ok_or_else(|| range("Invalid calendar string")),
            None => Ok(Calendar::default()),
        }
    }

    pub(crate) fn time_zone(
        &self,
        name: &str,
        ctx: *mut JSContext,
    ) -> Result<Option<TimeZone>, Fault> {
        self.text(name)
            .map(|id| TimeZone::try_from_str_with_provider(id, provider(ctx)?).map_err(fault))
            .transpose()
    }

    pub(crate) fn overflow(&self) -> Overflow {
        match self.text("overflow") {
            Some("reject") => Overflow::Reject,
            _ => Overflow::Constrain,
        }
    }

    pub(crate) fn disambiguation(&self) -> Disambiguation {
        match self.text("disambiguation") {
            Some("earlier") => Disambiguation::Earlier,
            Some("later") => Disambiguation::Later,
            Some("reject") => Disambiguation::Reject,
            _ => Disambiguation::Compatible,
        }
    }

    pub(crate) fn offset_option(&self, fallback: OffsetDisambiguation) -> OffsetDisambiguation {
        match self.text("offsetOption") {
            Some("prefer") => OffsetDisambiguation::Prefer,
            Some("use") => OffsetDisambiguation::Use,
            Some("ignore") => OffsetDisambiguation::Ignore,
            Some("reject") => OffsetDisambiguation::Reject,
            _ => fallback,
        }
    }

    pub(crate) fn unit(&self, name: &str) -> Option<Unit> {
        Some(match self.text(name)? {
            "auto" => Unit::Auto,
            "year" => Unit::Year,
            "month" => Unit::Month,
            "week" => Unit::Week,
            "day" => Unit::Day,
            "hour" => Unit::Hour,
            "minute" => Unit::Minute,
            "second" => Unit::Second,
            "millisecond" => Unit::Millisecond,
            "microsecond" => Unit::Microsecond,
            _ => Unit::Nanosecond,
        })
    }

    pub(crate) fn rounding_mode(&self) -> Option<RoundingMode> {
        Some(match self.text("roundingMode")? {
            "ceil" => RoundingMode::Ceil,
            "floor" => RoundingMode::Floor,
            "expand" => RoundingMode::Expand,
            "trunc" => RoundingMode::Trunc,
            "halfCeil" => RoundingMode::HalfCeil,
            "halfFloor" => RoundingMode::HalfFloor,
            "halfTrunc" => RoundingMode::HalfTrunc,
            "halfEven" => RoundingMode::HalfEven,
            _ => RoundingMode::HalfExpand,
        })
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
                RoundingIncrement::try_new(increment).map_err(fault)
            })
            .transpose()
    }

    pub(crate) fn difference(&self) -> Result<DifferenceSettings, Fault> {
        let mut settings = DifferenceSettings::default();
        settings.largest_unit = self.unit("largestUnit");
        settings.smallest_unit = self.unit("smallestUnit");
        settings.rounding_mode = self.rounding_mode();
        settings.increment = self.increment()?;
        Ok(settings)
    }

    pub(crate) fn rounding(&self) -> Result<RoundingOptions, Fault> {
        let mut options = RoundingOptions::default();
        options.largest_unit = self.unit("largestUnit");
        options.smallest_unit = self.unit("smallestUnit");
        options.rounding_mode = self.rounding_mode();
        options.increment = self.increment()?;
        Ok(options)
    }

    /// `toString`'s rounding: `fractionalSecondDigits` (a digit count, or absent for auto),
    /// `smallestUnit` and `roundingMode`.
    pub(crate) fn to_string_options(&self) -> ToStringRoundingOptions {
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
            smallest_unit: self.unit("smallestUnit"),
            rounding_mode: self.rounding_mode(),
        }
    }

    pub(crate) fn display_calendar(&self) -> DisplayCalendar {
        match self.text("calendarName") {
            Some("always") => DisplayCalendar::Always,
            Some("never") => DisplayCalendar::Never,
            Some("critical") => DisplayCalendar::Critical,
            _ => DisplayCalendar::Auto,
        }
    }

    pub(crate) fn display_offset(&self) -> DisplayOffset {
        match self.text("offset") {
            Some("never") => DisplayOffset::Never,
            _ => DisplayOffset::Auto,
        }
    }

    pub(crate) fn display_time_zone(&self) -> DisplayTimeZone {
        match self.text("timeZoneName") {
            Some("never") => DisplayTimeZone::Never,
            Some("critical") => DisplayTimeZone::Critical,
            _ => DisplayTimeZone::Auto,
        }
    }

    /// The date fields, regulated by `overflow` as V8's `DateRecord::Regulate` does: clamped
    /// into their types' ranges when constraining, refused out of them when rejecting.
    pub(crate) fn date(&self, overflow: Overflow) -> Result<CalendarFields, Fault> {
        let constrain = overflow == Overflow::Constrain;
        let month_code = self
            .text("monthCode")
            .map(|code| MonthCode::try_from_utf8(code.as_bytes()).map_err(fault))
            .transpose()?;
        let era = self
            .text("era")
            .map(|era| {
                TinyAsciiStr::<19>::try_from_utf8(era.as_bytes())
                    .map_err(|_| fault(TemporalError::range().with_message("Invalid era code.")))
            })
            .transpose()?;
        let year = self
            .number("year")
            .map(|year| int32(year, constrain))
            .transpose()?;
        let month = self
            .number("month")
            .map(|month| small(month, constrain))
            .transpose()?;
        let day = self
            .number("day")
            .map(|day| small(day, constrain))
            .transpose()?;
        let era_year = self
            .number("eraYear")
            .map(|year| int32(year, constrain))
            .transpose()?;
        Ok(CalendarFields {
            year,
            month,
            month_code,
            day,
            era,
            era_year,
        })
    }

    /// The time fields, regulated as V8's `TimeRecord::Regulate` does.
    pub(crate) fn time(&self, overflow: Overflow) -> Result<PartialTime, Fault> {
        let fields = [
            self.number("hour"),
            self.number("minute"),
            self.number("second"),
            self.number("millisecond"),
            self.number("microsecond"),
            self.number("nanosecond"),
        ];
        let maxima = [23.0, 59.0, 59.0, 999.0, 999.0, 999.0];
        if overflow == Overflow::Reject
            && fields
                .iter()
                .zip(maxima)
                .any(|(field, max)| !(0.0..=max).contains(&field.unwrap_or(0.0)))
        {
            return Err(range("Invalid time provided"));
        }
        let [hour, minute, second, millisecond, microsecond, nanosecond] =
            fields.map(|field| field.map(|value| clamp(value, 0.0, 999.0)));
        let byte = |value: Option<u16>, max: u16| {
            value
                .map(|value| value.min(max))
                .and_then(|value| u8::try_from(value).ok())
        };
        Ok(PartialTime {
            hour: byte(hour, 23),
            minute: byte(minute, 59),
            second: byte(second, 59),
            millisecond: millisecond.map(|value| value.min(999)),
            microsecond: microsecond.map(|value| value.min(999)),
            nanosecond: nanosecond.map(|value| value.min(999)),
        })
    }

    pub(crate) fn offset(&self) -> Result<Option<UtcOffset>, Fault> {
        self.text("offset")
            .map(|offset| UtcOffset::from_utf8(offset.as_bytes()).map_err(fault))
            .transpose()
    }
}

/// The calendar an identifier names, as V8's `CanonicalizeCalendar` and `temporal_capi` resolve
/// it (`islamic-rgsa` and `islamic` are ICU4C's but not Temporal's).
pub(crate) fn calendar_of(id: &str) -> Option<Calendar> {
    Calendar::try_from_utf8(id.as_bytes())
        .ok()
        .filter(|calendar| {
            calendar.identifier() != "islamic-rgsa" && !id.eq_ignore_ascii_case("islamic")
        })
}

fn clamp(value: f64, min: f64, max: f64) -> u16 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an integral value clamped into [0, 999]"
    )]
    let out = value.clamp(min, max) as u16;
    out
}

/// An `i32` field: clamped into range when constraining, refused out of it when rejecting.
fn int32(value: f64, constrain: bool) -> Result<i32, Fault> {
    let (min, max) = (f64::from(i32::MIN), f64::from(i32::MAX));
    if !constrain && !(min..=max).contains(&value) {
        return Err(range("Integer out of range."));
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "an integral value clamped into the i32 range"
    )]
    let out = value.clamp(min, max) as i32;
    Ok(out)
}

/// A month or day: clamped into an `i8`'s range when constraining (as V8 does), refused outside
/// a `u8`'s when rejecting.
fn small(value: f64, constrain: bool) -> Result<u8, Fault> {
    let (min, max) = if constrain {
        (0.0, 127.0)
    } else {
        (0.0, 255.0)
    };
    if !constrain && !(min..=max).contains(&value) {
        return Err(range("Integer out of range."));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an integral value clamped into the u8 range"
    )]
    let out = value.clamp(min, max) as u8;
    Ok(out)
}

/// A `RangeError` V8 words itself, "Temporal error: <text>".
#[cold]
#[inline(never)]
pub(crate) fn range(text: &str) -> Fault {
    Fault::Range(format!("Temporal error: {text}"))
}
