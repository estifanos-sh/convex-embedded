//! docs/spec/runtime/icu.yaml, Relative; docs/spec/runtime/engine.yaml, Natives

use super::{array, fault, index, small};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/icu.yaml, Relative; docs/spec/runtime/engine.yaml, Natives
pub(super) fn relative<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let style = small(call, 1)?;
    let at = call
        .state()
        .natives
        .intl
        .relative
        .open(tag.str(), style)
        .map_err(fault)?;
    Ok(call.ctx.number(f64::from(at)))
}

/// docs/spec/runtime/icu.yaml, Relative; docs/spec/runtime/engine.yaml, Natives
pub(super) fn format<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let value = call.number(1)?;
    let unit = small(call, 2)?;
    let automatic = call.boolean(3);
    let answer = call
        .state()
        .natives
        .intl
        .relative
        .format(at, value, unit, automatic)
        .map_err(fault)?;
    array(call, None, answer.strings())
}
