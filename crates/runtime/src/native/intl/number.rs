//! `Intl.NumberFormat` and `Intl.PluralRules`.

use icu::Strings;
use icu::number::Value;

use super::{array, fault, first, index};
use crate::native::{Call, Fault, Text};
use crate::sys::JSValue;

/// A number argument: a `Number`, or the exact decimal string the shim made of anything else.
enum Number {
    Double(f64),
    Decimal(Text),
}

impl Number {
    fn read(call: &Call<'_>, at: usize) -> Result<Self, Fault> {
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

/// `number(locale, spec)`: the index of a formatter for the resolved `locale` with the options of
/// `spec`, and its numbering system.
pub(super) fn number(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    Ok(array(
        call,
        &[JSValue::number(f64::from(at))],
        Strings(&answer),
    ))
}

/// `format(formatter, value)`: the parts, flat as `[type, value, …]`.
pub(super) fn format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let value = Number::read(call, 1)?;
    let answer = call
        .state()
        .natives
        .intl
        .number
        .format(at, value.value())
        .map_err(fault)?;
    Ok(array(call, &[], answer.strings()))
}

/// `range(formatter, start, end)`: the parts, flat as `[type, value, source, …]`.
pub(super) fn range(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    Ok(array(call, &[], answer.strings()))
}

/// `currencyDigits(code)`: the fraction digits ISO 4217 gives a currency.
pub(super) fn currency_digits(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let code = call.text(0)?.str().to_ascii_uppercase();
    let digits = call
        .state()
        .natives
        .intl
        .number
        .currency_digits(&code)
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(digits)))
}

/// `plurals(locale, ordinal, spec)`: the index of the rules, then their categories.
pub(super) fn plurals(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    Ok(array(
        call,
        &[JSValue::number(f64::from(at))],
        Strings(&answer),
    ))
}

/// `select(rules, value)`.
pub(super) fn select(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let value = call.number(1)?;
    let answer = call
        .state()
        .natives
        .intl
        .plural
        .select(at, value)
        .map_err(fault)?;
    Ok(first(call, &answer))
}

/// `selectRange(rules, start, end)`.
pub(super) fn select_range(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    Ok(first(call, &answer))
}
