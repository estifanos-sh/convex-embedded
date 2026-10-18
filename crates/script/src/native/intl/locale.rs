//! Language tags, available locales, and what ICU lists for a locale.

use icu::locale::{Keywords, Service, Values};

use super::{fault, strings, text};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

const SERVICES: [Service; 6] = [
    Service::Collator,
    Service::Number,
    Service::Date,
    Service::Plural,
    Service::List,
    Service::Segmenter,
];

/// `canonical(tag)`: the canonical form of a structurally valid tag, or `""` where V8 throws.
pub(super) fn canonical(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let canonical = call
        .state()
        .natives
        .intl
        .locale
        .canonical(&tag)
        .map_err(fault)?;
    Ok(call.string(canonical.as_deref().unwrap_or_default()))
}

/// `available(services, tag)`: the longest prefix of `tag` every service of the mask resolves
/// to, or `""`.
pub(super) fn available(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let mask = call.number(0)?;
    let tag = text(call, 1)?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the shim's mask of services, six bits"
    )]
    let mask = mask as i32;
    let services: Vec<Service> = SERVICES
        .into_iter()
        .filter(|service| mask & *service as i32 != 0)
        .collect();
    let found = call
        .state()
        .natives
        .intl
        .locale
        .available(&services, &tag)
        .map_err(fault)?;
    Ok(call.string(found.as_deref().unwrap_or_default()))
}

/// `valid(key, value, base)`: whether ICU accepts `value` for the Unicode extension `key` of
/// the locale `base`.
pub(super) fn valid(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let key = text(call, 0)?;
    let value = text(call, 1)?;
    let base = text(call, 2)?;
    let valid = call
        .state()
        .natives
        .intl
        .locale
        .valid(&key, &value, &base)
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
    let tag = text(call, 0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .likely(&tag, minimize)
        .map_err(fault)?;
    Ok(call.string(&found))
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
    let tag = text(call, 0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .keywords(kind, &tag)
        .map_err(fault)?;
    Ok(strings(call, &found))
}

/// `numbering(tag)`: the numbering system a locale writes numbers in.
pub(super) fn numbering(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .numbering(&tag)
        .map_err(fault)?;
    Ok(call.string(&found))
}

/// `zones(region)`: a region's canonical time zones, sorted.
pub(super) fn zones(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let region = text(call, 0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .zones(&region)
        .map_err(fault)?;
    Ok(strings(call, &found))
}

/// `direction(tag)`: `"rtl"` or `"ltr"`.
pub(super) fn direction(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let rtl = call
        .state()
        .natives
        .intl
        .locale
        .right_to_left(&tag)
        .map_err(fault)?;
    Ok(call.string(if rtl { "rtl" } else { "ltr" }))
}

/// `week(tag)`: the first day of a locale's week, then its weekend's days.
pub(super) fn week(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let days = call.state().natives.intl.locale.week(&tag).map_err(fault)?;
    let values: Vec<JSValue> = days
        .iter()
        .map(|day| JSValue::number(f64::from(*day)))
        .collect();
    Ok(call.array(&values))
}

/// `values(key)`: `Intl.supportedValuesOf(key)`, or `null` for a key it refuses.
pub(super) fn values(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let key = text(call, 0)?;
    let kind = match key.as_str() {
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
    Ok(strings(call, &found))
}
