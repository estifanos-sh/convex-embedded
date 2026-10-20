//! Number formatters (V8's `js-number-format.cc`): the options become the skeleton of the
//! formatter V8 builds, and the parts are flattened from ICU's fields as V8 flattens them.

use std::cell::{OnceCell, RefCell};
use std::ffi::{c_char, CStr};
use std::rc::Rc;

use crate::data::Reader;
use crate::formatted::{Fields, Formatted, Span, UFormattedValue};
use crate::{check, failed, opaque, Cache, Chars, Error, Id, Owned, Status, UChar, Writer};

opaque!(
    UNumberFormatter,
    UFormattedNumber,
    UNumberRangeFormatter,
    UFormattedNumberRange,
    UNumberingSystem,
);

const RANGE_COLLAPSE_AUTO: i32 = 0;
const IDENTITY_FALLBACK_APPROXIMATELY: i32 = 2;
const CATEGORY_NUMBER_RANGE_SPAN: i32 = 0x1002;
const PERCENT_FIELD: i32 = 8;

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn unumf_openForSkeletonAndLocale(
        skeleton: *const UChar,
        length: i32,
        locale: *const c_char,
        status: *mut Status,
    ) -> *mut UNumberFormatter;
    fn unumf_close(formatter: *mut UNumberFormatter);
    fn unumf_openResult(status: *mut Status) -> *mut UFormattedNumber;
    fn unumf_closeResult(result: *mut UFormattedNumber);
    fn unumf_formatDouble(
        formatter: *const UNumberFormatter,
        value: f64,
        result: *mut UFormattedNumber,
        status: *mut Status,
    );
    fn unumf_formatDecimal(
        formatter: *const UNumberFormatter,
        value: *const c_char,
        length: i32,
        result: *mut UFormattedNumber,
        status: *mut Status,
    );
    fn unumf_resultAsValue(
        result: *const UFormattedNumber,
        status: *mut Status,
    ) -> *const UFormattedValue;
    fn unumf_resultToDecimalNumber(
        result: *const UFormattedNumber,
        out: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn unumrf_openForSkeletonWithCollapseAndIdentityFallback(
        skeleton: *const UChar,
        length: i32,
        collapse: i32,
        fallback: i32,
        locale: *const c_char,
        error: *mut ParseError,
        status: *mut Status,
    ) -> *mut UNumberRangeFormatter;
    fn unumrf_close(formatter: *mut UNumberRangeFormatter);
    fn unumrf_openResult(status: *mut Status) -> *mut UFormattedNumberRange;
    fn unumrf_closeResult(result: *mut UFormattedNumberRange);
    fn unumrf_formatDoubleRange(
        formatter: *const UNumberRangeFormatter,
        first: f64,
        second: f64,
        result: *mut UFormattedNumberRange,
        status: *mut Status,
    );
    fn unumrf_formatDecimalRange(
        formatter: *const UNumberRangeFormatter,
        first: *const c_char,
        first_length: i32,
        second: *const c_char,
        second_length: i32,
        result: *mut UFormattedNumberRange,
        status: *mut Status,
    );
    fn unumrf_resultAsValue(
        result: *const UFormattedNumberRange,
        status: *mut Status,
    ) -> *const UFormattedValue;
    pub(crate) fn unumsys_open(locale: *const c_char, status: *mut Status)
        -> *mut UNumberingSystem;
    pub(crate) fn unumsys_close(system: *mut UNumberingSystem);
    pub(crate) fn unumsys_getName(system: *const UNumberingSystem) -> *const c_char;
    pub(crate) fn unumsys_isAlgorithmic(system: *const UNumberingSystem) -> i8;
    fn ucurr_getDefaultFractionDigits(code: *const UChar, status: *mut Status) -> i32;
}

/// ICU's `UParseError`, which a skeleton's parse writes.
#[repr(C)]
struct ParseError {
    line: i32,
    offset: i32,
    pre: [UChar; 16],
    post: [UChar; 16],
}

/// A number the way ECMA-402's `ToIntlMathematicalValue` hands it on: a `Number`, or the exact
/// decimal string of a `BigInt` or a numeric string.
#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    Double(f64),
    Decimal(&'a str),
}

/// The shim's options string (`intl/number.ts`), `key=value` pairs joined by `;`, read in one
/// pass: a key it lacks reads as "".
#[derive(Default)]
pub(crate) struct Options<'a> {
    numbering_system: &'a str,
    style: &'a str,
    currency: &'a str,
    currency_display: &'a str,
    currency_sign: &'a str,
    unit: &'a str,
    unit_display: &'a str,
    notation: &'a str,
    compact_display: &'a str,
    use_grouping: &'a str,
    sign_display: &'a str,
    minimum_integer_digits: &'a str,
    minimum_fraction_digits: &'a str,
    maximum_fraction_digits: &'a str,
    minimum_significant_digits: &'a str,
    maximum_significant_digits: &'a str,
    rounding_increment: &'a str,
    rounding_mode: &'a str,
    trailing_zero_display: &'a str,
    rounding: &'a str,
}

impl<'a> Options<'a> {
    pub(crate) fn of(text: &'a str) -> Self {
        let mut out = Self::default();
        for (key, value) in text.split(';').filter_map(|pair| pair.split_once('=')) {
            let field = match key {
                "numberingSystem" => &mut out.numbering_system,
                "style" => &mut out.style,
                "currency" => &mut out.currency,
                "currencyDisplay" => &mut out.currency_display,
                "currencySign" => &mut out.currency_sign,
                "unit" => &mut out.unit,
                "unitDisplay" => &mut out.unit_display,
                "notation" => &mut out.notation,
                "compactDisplay" => &mut out.compact_display,
                "useGrouping" => &mut out.use_grouping,
                "signDisplay" => &mut out.sign_display,
                "minimumIntegerDigits" => &mut out.minimum_integer_digits,
                "minimumFractionDigits" => &mut out.minimum_fraction_digits,
                "maximumFractionDigits" => &mut out.maximum_fraction_digits,
                "minimumSignificantDigits" => &mut out.minimum_significant_digits,
                "maximumSignificantDigits" => &mut out.maximum_significant_digits,
                "roundingIncrement" => &mut out.rounding_increment,
                "roundingMode" => &mut out.rounding_mode,
                "trailingZeroDisplay" => &mut out.trailing_zero_display,
                "rounding" => &mut out.rounding,
                _ => continue,
            };
            *field = value;
        }
        out
    }
}

/// An option's integer, or 0.
fn integer(text: &str) -> i32 {
    text.parse().unwrap_or(0)
}

/// A skeleton, written in ASCII straight into the UTF-16 ICU parses: one is a few dozen units, so
/// it lives on the stack.
pub(crate) struct Skeleton {
    units: [UChar; 256],
    length: usize,
}

impl Skeleton {
    pub(crate) const fn new() -> Self {
        Self {
            units: [0; 256],
            length: 0,
        }
    }

    /// A stem or option: a space before a stem, none before the first one.
    pub(crate) fn stem(&mut self, text: &str) {
        if self.length > 0 {
            self.push(" ");
        }
        self.push(text);
    }

    fn push(&mut self, text: &str) {
        for &byte in text.as_bytes() {
            self.unit(byte);
        }
    }

    fn unit(&mut self, byte: u8) {
        if let Some(slot) = self.units.get_mut(self.length) {
            *slot = UChar::from(byte);
            self.length += 1;
        }
    }

    fn repeat(&mut self, byte: u8, count: i32) {
        for _ in 0..count.max(0) {
            self.unit(byte);
        }
    }

    fn units(&self) -> &[UChar] {
        self.units.get(..self.length).unwrap_or_default()
    }

    fn length(&self) -> i32 {
        i32::try_from(self.length).unwrap_or(0)
    }

    /// The notation V8 sets, where it sets one: any but the standard one.
    pub(crate) fn notation(&mut self, spec: &Options<'_>) {
        match spec.notation {
            "scientific" => self.stem("scientific"),
            "engineering" => self.stem("engineering"),
            "compact" if spec.compact_display == "long" => self.stem("compact-long"),
            "compact" => self.stem("compact-short"),
            _ => {}
        }
    }

    /// The rounding mode, integer width and precision V8 sets (`SetDigitOptionsToFormatter`).
    pub(crate) fn digits(&mut self, spec: &Options<'_>) {
        self.stem(match spec.rounding_mode {
            "ceil" => "rounding-mode-ceiling",
            "floor" => "rounding-mode-floor",
            "expand" => "rounding-mode-up",
            "trunc" => "rounding-mode-down",
            "halfCeil" => "rounding-mode-half-ceiling",
            "halfFloor" => "rounding-mode-half-floor",
            "halfTrunc" => "rounding-mode-half-down",
            "halfEven" => "rounding-mode-half-even",
            _ => "rounding-mode-half-up",
        });
        let width = integer(spec.minimum_integer_digits);
        if width > 1 {
            self.stem("integer-width/*");
            self.repeat(b'0', width);
        }
        let min_fraction = integer(spec.minimum_fraction_digits);
        let max_fraction = integer(spec.maximum_fraction_digits);
        let min_significant = integer(spec.minimum_significant_digits);
        let max_significant = integer(spec.maximum_significant_digits);
        let increment = integer(spec.rounding_increment).max(1);
        if increment == 1 {
            match spec.rounding {
                "significant" => {
                    self.stem("");
                    self.significant(min_significant, max_significant);
                }
                rounding @ ("more" | "less") => {
                    self.fraction(min_fraction, max_fraction);
                    self.unit(b'/');
                    self.significant(min_significant, max_significant);
                    self.unit(if rounding == "more" { b'r' } else { b's' });
                }
                _ => self.fraction(min_fraction, max_fraction),
            }
        } else {
            // `incrementExact(increment, -maximumFractionDigits)`: ECMA-402 holds the minimum
            // fraction digits equal to the maximum where an increment is set, and the skeleton's
            // fraction digits are both.
            self.stem("precision-increment/");
            self.increment(increment, max_fraction);
        }
        if spec.trailing_zero_display == "stripIfInteger" {
            self.push("/w");
        }
    }

    fn fraction(&mut self, min: i32, max: i32) {
        if min == 0 && max == 0 {
            self.stem("precision-integer");
            return;
        }
        self.stem(".");
        self.repeat(b'0', min);
        self.repeat(b'#', max - min);
    }

    fn significant(&mut self, min: i32, max: i32) {
        self.repeat(b'@', min);
        self.repeat(b'#', max - min);
    }

    /// `increment` with `digits` fraction digits: 5 with 2 is `0.05`.
    fn increment(&mut self, increment: i32, digits: i32) {
        let mut text = [0u8; 10];
        let mut at = text.len();
        let mut rest = increment.unsigned_abs();
        while rest > 0 {
            at -= 1;
            if let (Some(slot), Ok(digit)) = (text.get_mut(at), u8::try_from(rest % 10)) {
                *slot = b'0' + digit;
            }
            rest /= 10;
        }
        let written = text.get(at..).unwrap_or_default();
        let digits = usize::try_from(digits).unwrap_or(0);
        let whole = written.len().saturating_sub(digits);
        if whole == 0 {
            self.unit(b'0');
        }
        for &digit in written.get(..whole).unwrap_or_default() {
            self.unit(digit);
        }
        if digits > 0 {
            self.unit(b'.');
            for _ in written.len()..digits {
                self.unit(b'0');
            }
            for &digit in written.get(whole..).unwrap_or_default() {
                self.unit(digit);
            }
        }
    }

    /// The whole skeleton of `Intl.NumberFormat`'s options, its numbering system `nu` (not
    /// `latn`) adopted as V8 adopts its symbols.
    fn of(spec: &Options<'_>, nu: &[u8]) -> Self {
        let mut out = Self::new();
        if nu != b"latn" {
            out.stem("numbering-system/");
            for &byte in nu {
                out.unit(byte);
            }
        }
        match spec.style {
            "currency" => {
                out.stem("currency/");
                out.push(spec.currency);
                match spec.currency_display {
                    "code" => out.stem("unit-width-iso-code"),
                    "name" => out.stem("unit-width-full-name"),
                    "narrowSymbol" => out.stem("unit-width-narrow"),
                    _ => {}
                }
            }
            "unit" => {
                let unit = spec.unit;
                let (numerator, denominator) = unit.split_once("-per-").unwrap_or((unit, ""));
                if let Some(measure) = sanctioned(numerator) {
                    out.stem("measure-unit/");
                    out.push(measure);
                }
                if let Some(measure) = sanctioned(denominator) {
                    out.stem("per-measure-unit/");
                    out.push(measure);
                }
                match spec.unit_display {
                    "narrow" => out.stem("unit-width-narrow"),
                    "long" => out.stem("unit-width-full-name"),
                    _ => {}
                }
            }
            "percent" => out.stem("percent scale/100"),
            _ => {}
        }
        out.digits(spec);
        out.notation(spec);
        match spec.use_grouping {
            "false" => out.stem("group-off"),
            "min2" => out.stem("group-min2"),
            "always" => out.stem("group-on-aligned"),
            _ => {}
        }
        let accounting = spec.currency_sign == "accounting";
        let display = spec.sign_display;
        if (!display.is_empty() && display != "auto") || accounting {
            out.stem(match (display, accounting) {
                ("never", _) => "sign-never",
                ("always", false) => "sign-always",
                ("always", true) => "sign-accounting-always",
                ("exceptZero", false) => "sign-except-zero",
                ("exceptZero", true) => "sign-accounting-except-zero",
                ("negative", false) => "sign-negative",
                ("negative", true) => "sign-accounting-negative",
                (_, false) => "sign-auto",
                (_, true) => "sign-accounting",
            });
        }
        out
    }

    /// The formatter of this skeleton in `locale`.
    pub(crate) fn formatter(&self, locale: &Id) -> Result<Owned<UNumberFormatter>, Error> {
        let mut status = 0;
        // SAFETY: the skeleton's units and the NUL-terminated id live for the call.
        let made = unsafe {
            unumf_openForSkeletonAndLocale(
                self.units.as_ptr(),
                self.length(),
                locale.ptr(),
                &raw mut status,
            )
        };
        Owned::new(made, status, unumf_close)
    }

    /// `GetRangeFormatter`: the range formatter of this skeleton in `locale`.
    pub(crate) fn range(&self, locale: &Id) -> Result<Owned<UNumberRangeFormatter>, Error> {
        let mut status = 0;
        let mut error = ParseError {
            line: 0,
            offset: 0,
            pre: [0; 16],
            post: [0; 16],
        };
        // SAFETY: the skeleton's units and the NUL-terminated id live for the call.
        let made = unsafe {
            unumrf_openForSkeletonWithCollapseAndIdentityFallback(
                self.units().as_ptr(),
                self.length(),
                RANGE_COLLAPSE_AUTO,
                IDENTITY_FALLBACK_APPROXIMATELY,
                locale.ptr(),
                &raw mut error,
                &raw mut status,
            )
        };
        Owned::new(made, status, unumrf_close)
    }
}

/// A sanctioned simple unit (`IsSanctionedUnitIdentifier`) as ICU's measure unit, its type and
/// subtype.
fn sanctioned(unit: &str) -> Option<&'static str> {
    Some(match unit {
        "acre" => "area-acre",
        "bit" => "digital-bit",
        "byte" => "digital-byte",
        "celsius" => "temperature-celsius",
        "centimeter" => "length-centimeter",
        "day" => "duration-day",
        "degree" => "angle-degree",
        "fahrenheit" => "temperature-fahrenheit",
        "fluid-ounce" => "volume-fluid-ounce",
        "foot" => "length-foot",
        "gallon" => "volume-gallon",
        "gigabit" => "digital-gigabit",
        "gigabyte" => "digital-gigabyte",
        "gram" => "mass-gram",
        "hectare" => "area-hectare",
        "hour" => "duration-hour",
        "inch" => "length-inch",
        "kilobit" => "digital-kilobit",
        "kilobyte" => "digital-kilobyte",
        "kilogram" => "mass-kilogram",
        "kilometer" => "length-kilometer",
        "liter" => "volume-liter",
        "megabit" => "digital-megabit",
        "megabyte" => "digital-megabyte",
        "meter" => "length-meter",
        "microsecond" => "duration-microsecond",
        "mile" => "length-mile",
        "mile-scandinavian" => "length-mile-scandinavian",
        "milliliter" => "volume-milliliter",
        "millimeter" => "length-millimeter",
        "millisecond" => "duration-millisecond",
        "minute" => "duration-minute",
        "month" => "duration-month",
        "nanosecond" => "duration-nanosecond",
        "ounce" => "mass-ounce",
        "percent" => "concentr-percent",
        "petabyte" => "digital-petabyte",
        "pound" => "mass-pound",
        "second" => "duration-second",
        "stone" => "mass-stone",
        "terabit" => "digital-terabit",
        "terabyte" => "digital-terabyte",
        "week" => "duration-week",
        "yard" => "length-yard",
        "year" => "duration-year",
        _ => return None,
    })
}

/// Each locale id's numbering system, found once: its name and whether it is algorithmic.
pub(crate) struct Systems(Cache<()>);

impl Systems {
    pub(crate) fn new() -> Self {
        Self(Cache::new())
    }

    /// `NumberingSystem::createInstance(locale)`: its name and whether it is algorithmic.
    pub(crate) fn of(&mut self, id: &Id) -> Result<(&[u8], bool), Error> {
        let at = self.0.index(&[id.bytes()], |out| {
            let mut status = 0;
            // SAFETY: the id is NUL-terminated.
            let system = unsafe { unumsys_open(id.ptr(), &raw mut status) };
            let system = Owned::new(system, status, unumsys_close)?;
            // SAFETY: the system is live; its name is a NUL-terminated string it owns, copied
            // before it closes.
            unsafe {
                out.text(CStr::from_ptr(unumsys_getName(system.ptr())).to_bytes());
                out.text(if unumsys_isAlgorithmic(system.ptr()) == 0 {
                    b"0"
                } else {
                    b"1"
                });
            }
            Ok(())
        })?;
        let mut answer = crate::Strings(self.0.answer(at)?);
        let name = answer.next().unwrap_or_default().as_bytes();
        Ok((name, answer.next() == Some("1")))
    }

    /// The numbering system `Intl.NumberFormat` writes in: `latn` for an algorithmic one, or
    /// where there is none.
    fn number(&mut self, id: &Id) -> &[u8] {
        match self.of(id) {
            Ok((name, false)) => name,
            _ => b"latn",
        }
    }
}

/// One result a service formats every number into, opened at its first use.
pub(crate) struct Results {
    number: RefCell<Option<Owned<UFormattedNumber>>>,
    range: RefCell<Option<Owned<UFormattedNumberRange>>>,
}

impl Results {
    pub(crate) const fn new() -> Self {
        Self {
            number: RefCell::new(None),
            range: RefCell::new(None),
        }
    }

    /// `value` formatted by `formatter` into the number result, which `read` reads.
    pub(crate) fn format<T>(
        &self,
        formatter: &Owned<UNumberFormatter>,
        value: Value<'_>,
        read: impl FnOnce(&Owned<UFormattedNumber>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut held = self.number.borrow_mut();
        let result = match &mut *held {
            Some(result) => result,
            empty => {
                let mut status = 0;
                // SAFETY: ICU answers a new result or a failed status.
                let made = unsafe { unumf_openResult(&raw mut status) };
                empty.insert(Owned::new(made, status, unumf_closeResult)?)
            }
        };
        let mut status = 0;
        match value {
            // SAFETY: the formatter and the result are live.
            Value::Double(value) => unsafe {
                unumf_formatDouble(formatter.ptr(), value, result.ptr(), &raw mut status);
            },
            // SAFETY: as above, and the decimal lives for the call.
            Value::Decimal(text) => unsafe {
                unumf_formatDecimal(
                    formatter.ptr(),
                    text.as_ptr().cast(),
                    i32::try_from(text.len()).map_err(|_| failed(-1))?,
                    result.ptr(),
                    &raw mut status,
                );
            },
        }
        check(status)?;
        read(result)
    }

    /// The range from `start` to `end` formatted by `formatter` into the range result, which
    /// `read` reads. Where one end is a decimal string, both are: `decimal` writes a double as the
    /// decimal ICU holds of it.
    pub(crate) fn range<T>(
        &self,
        formatter: &Owned<UNumberRangeFormatter>,
        start: Value<'_>,
        end: Value<'_>,
        decimal: impl Fn(f64) -> Result<Chars, Error>,
        read: impl FnOnce(&Owned<UFormattedNumberRange>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut held = self.range.borrow_mut();
        let result = match &mut *held {
            Some(result) => result,
            empty => {
                let mut status = 0;
                // SAFETY: ICU answers a new result or a failed status.
                let made = unsafe { unumrf_openResult(&raw mut status) };
                empty.insert(Owned::new(made, status, unumrf_closeResult)?)
            }
        };
        let mut status = 0;
        match (start, end) {
            (Value::Double(start), Value::Double(end)) => {
                // SAFETY: the formatter and the result are live.
                unsafe {
                    unumrf_formatDoubleRange(
                        formatter.ptr(),
                        start,
                        end,
                        result.ptr(),
                        &raw mut status,
                    );
                }
            }
            (start, end) => {
                let held = |value: Value<'_>| match value {
                    Value::Double(value) => decimal(value),
                    Value::Decimal(text) => Ok(Chars::of(text)),
                };
                let (start, end) = (held(start)?, held(end)?);
                let (first, second) = (start.bytes(), end.bytes());
                // SAFETY: the formatter and the result are live, and both decimals live for the
                // call.
                unsafe {
                    unumrf_formatDecimalRange(
                        formatter.ptr(),
                        first.as_ptr().cast(),
                        i32::try_from(first.len()).map_err(|_| failed(-1))?,
                        second.as_ptr().cast(),
                        i32::try_from(second.len()).map_err(|_| failed(-1))?,
                        result.ptr(),
                        &raw mut status,
                    );
                }
            }
        }
        check(status)?;
        read(result)
    }
}

/// The formatted value of a number result.
pub(crate) fn number_value(result: &Owned<UFormattedNumber>) -> Result<Formatted<'_>, Error> {
    let mut status = 0;
    // SAFETY: the result is live.
    let value = unsafe { unumf_resultAsValue(result.ptr(), &raw mut status) };
    check(status)?;
    // SAFETY: the value is the result's, borrowed with it.
    Ok(unsafe { Formatted::new(value) })
}

/// The formatted value of a range result.
pub(crate) fn range_value(result: &Owned<UFormattedNumberRange>) -> Result<Formatted<'_>, Error> {
    let mut status = 0;
    // SAFETY: the result is live.
    let value = unsafe { unumrf_resultAsValue(result.ptr(), &raw mut status) };
    check(status)?;
    // SAFETY: the value is the result's, borrowed with it.
    Ok(unsafe { Formatted::new(value) })
}

/// `Intl.NumberFormat`'s formatter; its range formatter is built at its first range.
struct Number {
    formatter: Owned<UNumberFormatter>,
    unit: bool,
    range: OnceCell<Owned<UNumberRangeFormatter>>,
}

/// `Intl.NumberFormat`'s formatters.
pub struct Numbers {
    cache: Cache<Number>,
    systems: Systems,
    results: Results,
    fields: RefCell<Fields>,
    /// What writes a double as the decimal ICU holds of it: the unlimited precision formatter.
    exact: OnceCell<Owned<UNumberFormatter>>,
    reader: Rc<Reader>,
}

impl Numbers {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
            systems: Systems::new(),
            results: Results::new(),
            fields: RefCell::new(Fields::new()),
            exact: OnceCell::new(),
        }
    }

    /// The formatter for the resolved `locale` and the shim's options string `spec`, and what it
    /// answered: its numbering system.
    #[inline(never)]
    pub fn open(&mut self, locale: &str, spec: &str) -> Result<(u32, &[u8]), Error> {
        let (reader, systems) = (&self.reader, &mut self.systems);
        let at = self
            .cache
            .index(&[locale.as_bytes(), spec.as_bytes()], |out| {
                reader.with(|| Number::open(locale, &Options::of(spec), systems, out))?
            })?;
        Ok((at, self.cache.answer(at)?))
    }

    /// `formatToParts`: type and value of each part.
    #[inline(never)]
    pub fn format(&self, formatter: u32, value: Value<'_>) -> Result<crate::Bytes, Error> {
        let number = self.cache.get(formatter)?;
        self.reader.with(|| {
            self.results.format(&number.formatter, value, |result| {
                let nan = matches!(value, Value::Double(value) if value.is_nan());
                parts(
                    &mut self.fields.borrow_mut(),
                    number_value(result)?,
                    number.unit,
                    nan,
                    false,
                )
            })
        })?
    }

    /// `formatRangeToParts`: type, value and source of each part.
    #[inline(never)]
    pub fn range(
        &self,
        formatter: u32,
        start: Value<'_>,
        end: Value<'_>,
    ) -> Result<crate::Bytes, Error> {
        let number = self.cache.get(formatter)?;
        self.reader.with(|| {
            let range = crate::lazily(&number.range, || {
                let mut key = self.cache.key(formatter)?;
                let (locale, spec) = (
                    key.next().unwrap_or_default(),
                    key.next().unwrap_or_default(),
                );
                let nu = self.cache.answer(formatter)?.get(4..).unwrap_or_default();
                let made = Skeleton::of(&Options::of(spec), nu).range(&Id::tag(locale)?)?;
                Ok(made)
            })?;
            self.results.range(
                range,
                start,
                end,
                |value| self.exact(value),
                |result| {
                    parts(
                        &mut self.fields.borrow_mut(),
                        range_value(result)?,
                        number.unit,
                        false,
                        true,
                    )
                },
            )
        })?
    }

    /// The fraction digits ISO 4217 gives an upper-case currency code, or 2 (`CurrencyDigits`).
    #[inline(never)]
    pub fn currency_digits(&self, code: &str) -> Result<i32, Error> {
        let mut units = [0; 8];
        for (slot, unit) in units.iter_mut().zip(code.encode_utf16().take(7)) {
            *slot = unit;
        }
        self.reader.with(|| {
            let mut status = 0;
            // SAFETY: the code is NUL-terminated within its 8 units.
            let digits = unsafe { ucurr_getDefaultFractionDigits(units.as_ptr(), &raw mut status) };
            if status > 0 {
                2
            } else {
                digits
            }
        })
    }

    /// `value` as the decimal string ICU's quantity of the double holds (its shortest digits,
    /// ties to even), which a range of a double and a decimal formats from.
    fn exact(&self, value: f64) -> Result<Chars, Error> {
        if value.is_infinite() {
            return Ok(Chars::of(if value > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            }));
        }
        let formatter = crate::lazily(&self.exact, || {
            let mut skeleton = Skeleton::new();
            skeleton.stem("precision-unlimited");
            let made = skeleton.formatter(&Id::tag("und")?)?;
            Ok(made)
        })?;
        self.results
            .format(formatter, Value::Double(value), |result| {
                Chars::written(&mut |out, capacity, status| {
                    // SAFETY: the result is live and `out` holds `capacity` bytes and one more.
                    unsafe { unumf_resultToDecimalNumber(result.ptr(), out, capacity, status) }
                })
            })
    }
}

impl Number {
    fn open(
        tag: &str,
        spec: &Options<'_>,
        systems: &mut Systems,
        out: &mut Writer<'_>,
    ) -> Result<Self, Error> {
        let id = Id::tag(tag)?;
        let resolved = match spec.numbering_system {
            "" => id,
            system => id.keyword(c"nu", system)?,
        };
        let nu = systems.number(&resolved);
        out.text(nu);
        Ok(Self {
            formatter: Skeleton::of(spec, nu).formatter(&resolved)?,
            unit: spec.style == "unit",
            range: OnceCell::new(),
        })
    }
}

/// `ConstructParts`: each part's type and text, and its source when `sources`.
fn parts(
    fields: &mut Fields,
    formatted: Formatted<'_>,
    unit: bool,
    nan: bool,
    sources: bool,
) -> Result<crate::Bytes, Error> {
    let text = formatted.text()?;
    let mut answer = crate::Bytes::default();
    if text.is_empty() {
        return Ok(answer);
    }
    let (parts, ends) = fields.parts(formatted, text, None, Some(CATEGORY_NUMBER_RANGE_SPAN))?;
    let mut out = answer.writer();
    for &part in parts {
        let kind = match part.field {
            -1 => "literal",
            PERCENT_FIELD if unit => "unit",
            _ => number_part(part, text, nan),
        };
        out.text(kind.as_bytes());
        out.units(part.of(text));
        if sources {
            out.text(if part.within(ends[0]) {
                b"startRange"
            } else if part.within(ends[1]) {
                b"endRange"
            } else {
                b"shared"
            });
        }
    }
    Ok(answer)
}

/// The `formatToParts` type of a number field.
pub(crate) fn number_part(part: Span, text: &[UChar], nan: bool) -> &'static str {
    let units = part.of(text);
    match part.field {
        0 if nan => "nan",
        0 if units.first() == Some(&0x221E) || units == [0x49, 0x4E, 0x46] => "infinity",
        0 => "integer",
        1 => "fraction",
        2 => "decimal",
        3 => "exponentSeparator",
        4 => "exponentMinusSign",
        5 => "exponentInteger",
        6 => "group",
        7 => "currency",
        8 => "percentSign",
        10 if units.first() == Some(&UChar::from(b'+')) => "plusSign",
        10 => "minusSign",
        11 => "unit",
        12 => "compact",
        13 => "approximatelySign",
        _ => "literal",
    }
}
