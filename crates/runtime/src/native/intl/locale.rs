//! docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives

use icu::locale::{Keywords, Values};

use super::{array, fault, first};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn canonical<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .locale
        .canonical(tag.str())
        .map_err(fault)?;
    first(call, &answer)
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn available<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let service = call.text(0)?;
    let tag = call.text(1)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .available(service.str(), tag.str())
        .map_err(fault)?;
    Ok(call.ctx.string(found)?)
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn valid<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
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
    Ok(call.ctx.boolean(valid))
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn maximize<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    likely(call, false)
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn minimize<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    likely(call, true)
}

fn likely<'c>(call: &mut Call<'c>, minimize: bool) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .locale
        .likely(tag.str(), minimize)
        .map_err(fault)?;
    first(call, &answer)
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn calendars<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    keywords(call, Keywords::Calendars)
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn collations<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    keywords(call, Keywords::Collations)
}

fn keywords<'c>(call: &mut Call<'c>, kind: Keywords) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .keywords(kind, tag.str())
        .map_err(fault)?;
    array(call, None, found.strings())
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn numbering<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .numbering(tag.str())
        .map_err(fault)?;
    first(call, &found)
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn zones<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let region = call.text(0)?;
    let found = call
        .state()
        .natives
        .intl
        .locale
        .zones(region.str())
        .map_err(fault)?;
    array(call, None, found.strings())
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn direction<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let rtl = call
        .state()
        .natives
        .intl
        .locale
        .right_to_left(tag.str())
        .map_err(fault)?;
    Ok(call.ctx.string(if rtl { "rtl" } else { "ltr" })?)
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn week<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let days = call
        .state()
        .natives
        .intl
        .locale
        .week(tag.str())
        .map_err(fault)?;
    let ctx = call.ctx;
    Ok(ctx.array(days.iter().map(|day| ctx.number(f64::from(*day))))?)
}

/// docs/spec/runtime/icu.yaml, Locales; docs/spec/runtime/engine.yaml, Natives
pub(super) fn values<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let key = call.text(0)?;
    let kind = match key.str() {
        "calendar" => Values::Calendar,
        "collation" => Values::Collation,
        "currency" => Values::Currency,
        "numberingSystem" => Values::NumberingSystem,
        "timeZone" => Values::TimeZone,
        "unit" => Values::Unit,
        _ => return Ok(call.ctx.null()),
    };
    let found = call
        .state()
        .natives
        .intl
        .locale
        .values(kind)
        .map_err(fault)?;
    array(call, None, found.strings())
}
