//! docs/spec/runtime/icu.yaml, Dated; docs/spec/runtime/engine.yaml, Natives

use icu::Strings;

use super::{array, fault, first, index};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/icu.yaml, Dated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn zone<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let name = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .zone(name.str())
        .map_err(fault)?;
    first(call, &answer)
}

/// docs/spec/runtime/icu.yaml, Dated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn time_separator<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .time_separator(tag.str())
        .map_err(fault)?;
    first(call, &answer)
}

/// docs/spec/runtime/icu.yaml, Dated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn cycle<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .cycle(tag.str())
        .map_err(fault)?;
    first(call, &answer)
}

/// docs/spec/runtime/icu.yaml, Dated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn date_format<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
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
    array(call, Some(call.ctx.number(f64::from(at))), Strings(&answer))
}

/// docs/spec/runtime/icu.yaml, Dated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn format<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let ms = call.number(1)?;
    let answer = call
        .state()
        .natives
        .intl
        .date
        .format(at, ms)
        .map_err(fault)?;
    array(call, None, answer.strings())
}

/// docs/spec/runtime/icu.yaml, Dated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn range<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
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
    array(call, None, answer.strings())
}
