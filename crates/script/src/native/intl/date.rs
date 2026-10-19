//! `Intl.DateTimeFormat`.

use icu::Strings;

use super::{array, fault, first, index};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `timeZone(name)`: the time zone's id as `resolvedOptions` answers it, or `""` for one V8
/// refuses.
pub(super) fn zone(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let name = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .zone(name.str())
        .map_err(fault)?;
    Ok(first(call, &answer))
}

/// `timeSeparator(tag)`: the separator a locale's duration clock fields are joined with.
pub(super) fn time_separator(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .time_separator(tag.str())
        .map_err(fault)?;
    Ok(first(call, &answer))
}

/// `cycle(tag)`: the hour cycle of a locale's times.
pub(super) fn cycle(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .cycle(tag.str())
        .map_err(fault)?;
    Ok(first(call, &answer))
}

/// `dateFormat(tag, spec)`: the index of a formatter for the locale `tag` and the options of
/// `spec` (`skeleton`, or `date` and `time` styles; `cycle`, `zone`; `plain=1` to match a
/// skeleton as `DateFormat::createInstanceForSkeleton` does), then its pattern, calendar and
/// numbering system, and the skeleton of its pattern.
pub(super) fn date_format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let spec = call.text(1)?;
    let (at, answer) = call
        .state()
        .natives
        .intl
        .date
        .open(tag.str(), spec.str())
        .map_err(fault)?;
    let answer = answer.to_vec();
    Ok(array(
        call,
        &[JSValue::number(f64::from(at))],
        Strings(&answer),
    ))
}

/// `formatDate(formatter, ms)`: the parts of the instant, flat as `[type, value, …]`.
pub(super) fn format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let ms = call.number(1)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .format(at, ms)
        .map_err(fault)?;
    Ok(array(call, &[], answer.strings()))
}

/// `formatDateRange(formatter, x, y)`: the parts of the range, flat as `[type, value, source, …]`.
pub(super) fn range(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let x = call.number(1)?;
    let y = call.number(2)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .range(at, x, y)
        .map_err(fault)?;
    Ok(array(call, &[], answer.strings()))
}
