//! Language tags, available locales, and what ICU lists for a locale.

use icu::locale::{Keywords, Values};

use super::{array, fault, first};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `canonical(tag)`: the canonical form of a structurally valid tag, or `""` where V8 throws.
pub(super) fn canonical(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .locale
        .canonical(tag.str())
        .map_err(fault)?;
    Ok(first(call, &answer))
}

/// `available(service, tag)`: the longest prefix of `tag` the service resolves to, or `""`.
pub(super) fn available(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let service = call.text(0)?;
    let tag = call.text(1)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .available(service.str(), tag.str())
        .map_err(fault)?;
    Ok(call.string(found))
}

/// `valid(key, value, base)`: whether ICU accepts `value` for the Unicode extension `key` of
/// the locale `base`.
pub(super) fn valid(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let key = call.text(0)?;
    let value = call.text(1)?;
    let base = call.text(2)?;
    let valid = call
        .state()
        .natives
        .intl
        .locale
        .valid(key.str(), value.str(), base.str())
        .map_err(fault)?;
    Ok(Call::boolean_value(valid))
}

/// `maximize(tag)`.
pub(super) fn maximize(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    likely(call, false)
}

/// `minimize(tag)`.
pub(super) fn minimize(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    likely(call, true)
}

fn likely(call: &mut Call<'_>, minimize: bool) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .locale
        .likely(tag.str(), minimize)
        .map_err(fault)?;
    Ok(first(call, &answer))
}

/// `calendars(tag)`: the calendars commonly used where a locale is.
pub(super) fn calendars(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    keywords(call, Keywords::Calendars)
}

/// `collations(tag)`: the collation types a locale lists.
pub(super) fn collations(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    keywords(call, Keywords::Collations)
}

fn keywords(call: &mut Call<'_>, kind: Keywords) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .keywords(kind, tag.str())
        .map_err(fault)?;
    Ok(array(call, &[], found.strings()))
}

/// `numbering(tag)`: the numbering system a locale writes numbers in.
pub(super) fn numbering(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .numbering(tag.str())
        .map_err(fault)?;
    Ok(first(call, &found))
}

/// `zones(region)`: a region's canonical time zones, sorted.
pub(super) fn zones(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let region = call.text(0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .zones(region.str())
        .map_err(fault)?;
    Ok(array(call, &[], found.strings()))
}

/// `direction(tag)`: `"rtl"` or `"ltr"`.
pub(super) fn direction(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let rtl = call
        .state()
        .natives
        .intl
        .locale
        .right_to_left(tag.str())
        .map_err(fault)?;
    Ok(call.string(if rtl { "rtl" } else { "ltr" }))
}

/// `week(tag)`: the first day of a locale's week, then its weekend's days.
pub(super) fn week(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let days = call
        .state()
        .natives
        .intl
        .locale
        .week(tag.str())
        .map_err(fault)?;
    let values: Vec<JSValue> = days
        .iter()
        .map(|day| JSValue::number(f64::from(*day)))
        .collect();
    Ok(call.array(&values))
}

/// `values(key)`: `Intl.supportedValuesOf(key)`, or `null` for a key it refuses.
pub(super) fn values(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let key = call.text(0)?;
    let kind = match key.str() {
        "calendar" => Values::Calendar,
        "collation" => Values::Collation,
        "currency" => Values::Currency,
        "numberingSystem" => Values::NumberingSystem,
        "timeZone" => Values::TimeZone,
        "unit" => Values::Unit,
        _ => return Ok(JSValue::NULL),
    };
    let found = call
        .state()
        .natives
        .intl
        .locale
        .values(kind)
        .map_err(fault)?;
    Ok(array(call, &[], found.strings()))
}
