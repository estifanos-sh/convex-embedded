//! docs/spec/runtime/icu.yaml, Segmented; docs/spec/runtime/engine.yaml, Natives

use super::{fault, index, small};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// docs/spec/runtime/icu.yaml, Segmented; docs/spec/runtime/engine.yaml, Natives
pub(super) fn segmenter(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let locale = call.text(0)?;
    let granularity = small(call, 1)?;
    let at = call
        .state()
        .natives
        .intl
        .segment
        .open(locale.str(), granularity)
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(at)))
}

/// docs/spec/runtime/icu.yaml, Segmented; docs/spec/runtime/engine.yaml, Natives
pub(super) fn segments(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let units: Vec<u16> = call
        .bytes(1)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let answer = call
        .state()
        .natives
        .intl
        .segment
        .segments(at, &units)
        .map_err(fault)?;
    let values: Vec<JSValue> = answer
        .strings()
        .filter_map(|number| number.parse::<u32>().ok())
        .map(|value| JSValue::number(f64::from(value)))
        .collect();
    Ok(call.array(&values))
}
