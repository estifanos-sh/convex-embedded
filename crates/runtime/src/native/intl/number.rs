//! docs/spec/runtime/icu.yaml, Numbered; docs/spec/runtime/engine.yaml, Natives

use icu::Strings;
use icu::number::Value;

use super::{array, fault, first, index};
use crate::native::{Call, Fault};
use crate::value::{Held, Text};

/// docs/spec/runtime/icu.yaml, Numbered; docs/spec/runtime/engine.yaml, Natives
enum Number<'c> {
    Double(f64),
    Decimal(Text<'c>),
}

impl<'c> Number<'c> {
    fn read(call: &Call<'c>, at: usize) -> Result<Self, Fault> {
        if !call.arg(at).is_string() {
            return Ok(Self::Double(call.number(at)?));
        }
        let text = call.text(at)?;
        Ok(match text.str() {
            "NaN" => Self::Double(f64::NAN),
            "Infinity" => Self::Double(f64::INFINITY),
            "-Infinity" => Self::Double(f64::NEG_INFINITY),
            _ => Self::Decimal(text),
        })
    }

    fn value(&self) -> Value<'_> {
        match self {
            Self::Double(value) => Value::Double(*value),
            Self::Decimal(text) => Value::Decimal(text.str()),
        }
    }
}

/// docs/spec/runtime/icu.yaml, Numbered; docs/spec/runtime/engine.yaml, Natives
pub(super) fn number<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let locale = call.text(0)?;
    let spec = call.text(1)?;
    let (at, answer) = call
        .state()
        .natives
        .intl
        .number
        .open(locale.str(), spec.str())
        .map_err(fault)?;
    let answer = answer.to_vec();
    array(call, Some(call.ctx.number(f64::from(at))), Strings(&answer))
}

/// docs/spec/runtime/icu.yaml, Numbered; docs/spec/runtime/engine.yaml, Natives
pub(super) fn format<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let value = Number::read(call, 1)?;
    let answer = call
        .state()
        .natives
        .intl
        .number
        .format(at, value.value())
        .map_err(fault)?;
    array(call, None, answer.strings())
}

/// docs/spec/runtime/icu.yaml, Numbered; docs/spec/runtime/engine.yaml, Natives
pub(super) fn range<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let start = Number::read(call, 1)?;
    let end = Number::read(call, 2)?;
    let answer = call
        .state()
        .natives
        .intl
        .number
        .range(at, start.value(), end.value())
        .map_err(fault)?;
    array(call, None, answer.strings())
}

/// docs/spec/runtime/icu.yaml, Numbered; docs/spec/runtime/engine.yaml, Natives
pub(super) fn currency_digits<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let code = call.text(0)?.str().to_ascii_uppercase();
    let digits = call
        .state()
        .natives
        .intl
        .number
        .currency_digits(&code)
        .map_err(fault)?;
    Ok(call.ctx.number(f64::from(digits)))
}

/// docs/spec/runtime/icu.yaml, Plural; docs/spec/runtime/engine.yaml, Natives
pub(super) fn plurals<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let locale = call.text(0)?;
    let ordinal = call.boolean(1);
    let spec = call.text(2)?;
    let (at, answer) = call
        .state()
        .natives
        .intl
        .plural
        .open(locale.str(), ordinal, spec.str())
        .map_err(fault)?;
    let answer = answer.to_vec();
    array(call, Some(call.ctx.number(f64::from(at))), Strings(&answer))
}

/// docs/spec/runtime/icu.yaml, Plural; docs/spec/runtime/engine.yaml, Natives
pub(super) fn select<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let value = call.number(1)?;
    let answer = call
        .state()
        .natives
        .intl
        .plural
        .select(at, value)
        .map_err(fault)?;
    first(call, &answer)
}

/// docs/spec/runtime/icu.yaml, Plural; docs/spec/runtime/engine.yaml, Natives
pub(super) fn select_range<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let start = call.number(1)?;
    let end = call.number(2)?;
    let answer = call
        .state()
        .natives
        .intl
        .plural
        .range(at, start, end)
        .map_err(fault)?;
    first(call, &answer)
}
