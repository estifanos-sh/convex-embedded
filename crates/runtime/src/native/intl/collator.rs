//! docs/spec/runtime/icu.yaml, Collated; docs/spec/runtime/engine.yaml, Natives

use icu::Strings;

use super::{array, fault, index};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/icu.yaml, Collated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn collator<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let tag = call.text(0)?;
    let spec = call.text(1)?;
    let (at, answer) = call
        .state()
        .natives
        .intl
        .collator
        .open(tag.str(), spec.str())
        .map_err(fault)?;
    let answer = answer.to_vec();
    array(call, Some(call.ctx.number(f64::from(at))), Strings(&answer))
}

/// docs/spec/runtime/icu.yaml, Collated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn compare<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let left = call.text(1)?;
    let right = call.text(2)?;
    let order = call
        .state()
        .natives
        .intl
        .collator
        .compare(at, left.str(), right.str())
        .map_err(fault)?;
    Ok(call.ctx.number(f64::from(order)))
}
