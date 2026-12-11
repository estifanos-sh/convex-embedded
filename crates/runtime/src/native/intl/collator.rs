//! docs/spec/runtime/icu.yaml, Collated; docs/spec/runtime/engine.yaml, Natives

use icu::Strings;

use super::{array, fault, index};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// docs/spec/runtime/icu.yaml, Collated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn collator(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    Ok(array(
        call,
        &[JSValue::number(f64::from(at))],
        Strings(&answer),
    ))
}

/// docs/spec/runtime/icu.yaml, Collated; docs/spec/runtime/engine.yaml, Natives
pub(super) fn compare(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    Ok(JSValue::number(f64::from(order)))
}
