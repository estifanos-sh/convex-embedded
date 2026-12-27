//! docs/spec/runtime/icu.yaml, Listed; docs/spec/runtime/engine.yaml, Natives

use super::{array, fault, index, small, string_array};
use crate::native::{Call, Fault};
use crate::value::{Held, Text};

/// docs/spec/runtime/icu.yaml, Listed; docs/spec/runtime/engine.yaml, Natives
pub(super) fn list<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let locale = call.text(0)?;
    let kind = small(call, 1)?;
    let style = small(call, 2)?;
    let at = call
        .state()
        .natives
        .intl
        .list
        .open(locale.str(), kind, style)
        .map_err(fault)?;
    Ok(call.ctx.number(f64::from(at)))
}

/// docs/spec/runtime/icu.yaml, Listed; docs/spec/runtime/engine.yaml, Natives
pub(super) fn format<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let items = string_array(call, 1)?;
    let borrowed: Vec<&str> = items
        .iter()
        .map(|item| item.as_ref().map_or_default(Text::str))
        .collect();
    let answer = call
        .state()
        .natives
        .intl
        .list
        .format(at, &borrowed)
        .map_err(fault)?;
    array(call, None, answer.strings())
}
