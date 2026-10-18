//! `Intl.Segmenter`.

use super::{fault, index, small, text};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `segmenter(locale, granularity)`: the index of a break iterator (`0` grapheme, `1` word, `2`
/// sentence).
pub(super) fn segmenter(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let locale = text(call, 0)?;
    let granularity = small(call, 1)?;
    let at = call
        .state()
        .natives
        .intl
        .segment
        .open(&locale, granularity)
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(at)))
}

/// `segments(segmenter, units)`: the segments of a string's UTF-16 code units, flat as
/// `[start, wordLike, …, length]`.
pub(super) fn segments(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let units: Vec<u16> = call
        .bytes(1)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let found = call
        .state()
        .natives
        .intl
        .segment
        .segments(at, &units)
        .map_err(fault)?;
    let values: Vec<JSValue> = found
        .iter()
        .map(|value| JSValue::number(f64::from(*value)))
        .collect();
    Ok(call.array(&values))
}
