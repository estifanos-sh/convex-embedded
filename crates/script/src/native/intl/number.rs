//! `Intl.NumberFormat` and `Intl.PluralRules`.

use icu::number::{
    CompactDisplay, CurrencyDisplay, Digits, Grouping, Mode, Notation, Options, Part, Rounding,
    SignDisplay, Style, UnitDisplay, Value,
};

use super::{fault, index, text};
use crate::native::{Call, Fault, Text};
use crate::sys::JSValue;

/// The options string the shim hands a formatter: `key=value` pairs joined by `;`.
struct Spec<'a>(&'a str);

impl<'a> Spec<'a> {
    fn get(&self, key: &str) -> &'a str {
        self.0
            .split(';')
            .find_map(|pair| {
                pair.strip_prefix(key)
                    .and_then(|rest| rest.strip_prefix('='))
            })
            .unwrap_or_default()
    }

    fn number(&self, key: &str) -> i32 {
        self.get(key).parse().unwrap_or(0)
    }

    fn digits(&self) -> Digits {
        Digits {
            min_integer: self.number("minimumIntegerDigits"),
            min_fraction: self.number("minimumFractionDigits"),
            max_fraction: self.number("maximumFractionDigits"),
            min_significant: self.number("minimumSignificantDigits"),
            max_significant: self.number("maximumSignificantDigits"),
            increment: self.number("roundingIncrement").max(1),
            rounding: match self.get("rounding") {
                "significant" => Rounding::Significant,
                "more" => Rounding::MorePrecision,
                "less" => Rounding::LessPrecision,
                _ => Rounding::Fraction,
            },
            mode: match self.get("roundingMode") {
                "ceil" => Mode::Ceil,
                "floor" => Mode::Floor,
                "expand" => Mode::Expand,
                "trunc" => Mode::Trunc,
                "halfCeil" => Mode::HalfCeil,
                "halfFloor" => Mode::HalfFloor,
                "halfTrunc" => Mode::HalfTrunc,
                "halfEven" => Mode::HalfEven,
                _ => Mode::HalfExpand,
            },
            strip: self.get("trailingZeroDisplay") == "stripIfInteger",
        }
    }

    fn options(&self) -> Options {
        let mut options = Options {
            digits: self.digits(),
            style: match self.get("style") {
                "percent" => Style::Percent,
                "currency" => Style::Currency,
                "unit" => Style::Unit,
                _ => Style::Decimal,
            },
            currency_display: match self.get("currencyDisplay") {
                "code" => CurrencyDisplay::Code,
                "name" => CurrencyDisplay::Name,
                "narrowSymbol" => CurrencyDisplay::NarrowSymbol,
                _ => CurrencyDisplay::Symbol,
            },
            accounting: self.get("currencySign") == "accounting",
            unit_display: match self.get("unitDisplay") {
                "narrow" => UnitDisplay::Narrow,
                "long" => UnitDisplay::Long,
                _ => UnitDisplay::Short,
            },
            notation: match self.get("notation") {
                "scientific" => Notation::Scientific,
                "engineering" => Notation::Engineering,
                "compact" => Notation::Compact,
                _ => Notation::Standard,
            },
            compact_display: if self.get("compactDisplay") == "long" {
                CompactDisplay::Long
            } else {
                CompactDisplay::Short
            },
            grouping: match self.get("useGrouping") {
                "false" => Grouping::Off,
                "min2" => Grouping::Min2,
                "always" => Grouping::Always,
                _ => Grouping::Auto,
            },
            sign: match self.get("signDisplay") {
                "never" => SignDisplay::Never,
                "always" => SignDisplay::Always,
                "exceptZero" => SignDisplay::ExceptZero,
                "negative" => SignDisplay::Negative,
                _ => SignDisplay::Auto,
            },
            currency: [0; 4],
            unit: [0; 64],
        };
        copy(&mut options.currency, self.get("currency"));
        copy(&mut options.unit, self.get("unit"));
        options
    }
}

/// `text` into `out`, NUL-terminated, cut short to fit.
fn copy(out: &mut [u8], text: &str) {
    let length = text.len().min(out.len().saturating_sub(1));
    if let (Some(to), Some(from)) = (out.get_mut(..length), text.as_bytes().get(..length)) {
        to.copy_from_slice(from);
    }
}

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
    let locale = text(call, 0)?;
    let spec = text(call, 1)?;
    let spec = Spec(&spec);
    let numbers = &mut call.state().natives.intl.number;
    let at = numbers
        .open(&locale, spec.get("numberingSystem"), &spec.options())
        .map_err(fault)?;
    let numbering = numbers.numbering(at).map_err(fault)?.to_owned();
    let out = [JSValue::number(f64::from(at)), call.string(&numbering)];
    Ok(call.array(&out))
}

/// `format(formatter, value)`: the parts, flat as `[type, value, …]`.
pub(super) fn format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let value = Number::read(call, 1)?;
    let parts = call
        .state()
        .natives
        .intl
        .number
        .format(at, value.value())
        .map_err(fault)?;
    Ok(flat(call, &parts))
}

/// `range(formatter, start, end)`: the parts, flat as `[type, value, source, …]`.
pub(super) fn range(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let start = Number::read(call, 1)?;
    let end = Number::read(call, 2)?;
    let parts = call
        .state()
        .natives
        .intl
        .number
        .range(at, start.value(), end.value())
        .map_err(fault)?;
    Ok(flat(call, &parts))
}

fn flat(call: &Call<'_>, parts: &[Part]) -> JSValue {
    let mut out = Vec::with_capacity(parts.len() * 3);
    for part in parts {
        out.push(call.string(&part.kind));
        out.push(call.string(&part.value));
        if let Some(source) = &part.source {
            out.push(call.string(source));
        }
    }
    call.array(&out)
}

/// `currencyDigits(code)`: the fraction digits ISO 4217 gives a currency.
pub(super) fn currency_digits(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let code = text(call, 0)?.to_ascii_uppercase();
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
    let locale = text(call, 0)?;
    let ordinal = call.boolean(1);
    let spec = text(call, 2)?;
    let plural = &mut call.state().natives.intl.plural;
    let at = plural
        .open(&locale, ordinal, &Spec(&spec).options())
        .map_err(fault)?;
    let categories = plural.categories(at).map_err(fault)?.to_vec();
    let mut out = vec![JSValue::number(f64::from(at))];
    out.extend(categories.iter().map(|category| call.string(category)));
    Ok(call.array(&out))
}

/// `select(rules, value)`.
pub(super) fn select(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let value = call.number(1)?;
    let category = call
        .state()
        .natives
        .intl
        .plural
        .select(at, value)
        .map_err(fault)?;
    Ok(call.string(category))
}

/// `selectRange(rules, start, end)`.
pub(super) fn select_range(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let start = call.number(1)?;
    let end = call.number(2)?;
    let category = call
        .state()
        .natives
        .intl
        .plural
        .range(at, start, end)
        .map_err(fault)?;
    Ok(call.string(category))
}
