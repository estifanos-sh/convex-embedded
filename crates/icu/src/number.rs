//! docs/spec/runtime/icu.yaml, Numbered

use std::ffi::{CStr, c_char};

use crate::ffi::{Chars, Id, Lazy, Owned, Status, UChar, opaque};
use crate::formatted::{Fields, Formatted, Ranges, Span, UFormattedValue, emit};
use crate::locale::UNITS;
use crate::{Bytes, Cache, Error, Icu, Spec, Writer, check, failed};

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
/// docs/spec/runtime/icu.yaml, Numbered
const SKELETON_UNITS: usize = 256;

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

/// docs/spec/runtime/icu.yaml, Numbered
#[repr(C)]
struct ParseError {
    line: i32,
    offset: i32,
    pre: [UChar; 16],
    post: [UChar; 16],
}

/// docs/spec/runtime/icu.yaml, Numbered
#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    Double(f64),
    Decimal(&'a str),
}

/// docs/spec/runtime/icu.yaml, Numbered
pub(crate) enum Ends {
    Doubles(f64, f64),
    Decimals(Chars, Chars),
}

/// docs/spec/runtime/icu.yaml, Numbered
pub(crate) struct Skeleton(Vec<UChar>);

impl Skeleton {
    pub(crate) const fn new() -> Self {
        Self(Vec::new())
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    pub(crate) fn stem(&mut self, text: &str) {
        if !self.0.is_empty() {
            self.push(" ");
        }
        self.push(text);
    }

    fn push(&mut self, text: &str) {
        self.0.extend(text.bytes().map(UChar::from));
        self.0.truncate(SKELETON_UNITS);
    }

    fn repeat(&mut self, byte: u8, count: i32) {
        let count = usize::try_from(count).unwrap_or(0).min(SKELETON_UNITS);
        self.0.resize(self.0.len() + count, UChar::from(byte));
        self.0.truncate(SKELETON_UNITS);
    }

    fn length(&self) -> i32 {
        i32::try_from(self.0.len()).unwrap_or(0)
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    pub(crate) fn notation(&mut self, spec: Spec<'_>) {
        match spec.get("notation") {
            "scientific" => self.stem("scientific"),
            "engineering" => self.stem("engineering"),
            "compact" if spec.get("compactDisplay") == "long" => self.stem("compact-long"),
            "compact" => self.stem("compact-short"),
            _ => {}
        }
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    pub(crate) fn digits(&mut self, spec: Spec<'_>) {
        self.stem(match spec.get("roundingMode") {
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
        let width = spec.number("minimumIntegerDigits");
        if width > 1 {
            self.stem("integer-width/*");
            self.repeat(b'0', width);
        }
        let min_fraction = spec.number("minimumFractionDigits");
        let max_fraction = spec.number("maximumFractionDigits");
        let min_significant = spec.number("minimumSignificantDigits");
        let max_significant = spec.number("maximumSignificantDigits");
        match (
            spec.number("roundingIncrement").max(1),
            spec.get("rounding"),
        ) {
            (1, "significant") => {
                self.stem("");
                self.significant(min_significant, max_significant);
            }
            (1, rounding @ ("more" | "less")) => {
                self.fraction(min_fraction, max_fraction);
                self.push("/");
                self.significant(min_significant, max_significant);
                self.push(if rounding == "more" { "r" } else { "s" });
            }
            (1, _) => self.fraction(min_fraction, max_fraction),
            (increment, _) => {
                // docs/spec/runtime/icu.yaml, Numbered
                self.stem("precision-increment/");
                self.increment(increment, max_fraction);
            }
        }
        if spec.get("trailingZeroDisplay") == "stripIfInteger" {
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

    /// docs/spec/runtime/icu.yaml, Numbered
    fn increment(&mut self, increment: i32, digits: i32) {
        let digits = usize::try_from(digits).unwrap_or(0);
        let text = format!("{:0>width$}", increment.unsigned_abs(), width = digits + 1);
        let (whole, fraction) = text.split_at(text.len() - digits);
        self.push(whole);
        if !fraction.is_empty() {
            self.push(".");
            self.push(fraction);
        }
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    fn of(spec: Spec<'_>, nu: &[u8]) -> (Self, &'static str) {
        let mut out = Self::new();
        let mut percent = "percentSign";
        if nu != b"latn" {
            out.stem("numbering-system/");
            out.push(std::str::from_utf8(nu).unwrap_or_default());
        }
        match spec.get("style") {
            "currency" => {
                out.stem("currency/");
                out.push(spec.get("currency"));
                match spec.get("currencyDisplay") {
                    "code" => out.stem("unit-width-iso-code"),
                    "name" => out.stem("unit-width-full-name"),
                    "narrowSymbol" => out.stem("unit-width-narrow"),
                    _ => {}
                }
            }
            "unit" => {
                percent = "unit";
                let unit = spec.get("unit");
                let (numerator, denominator) = unit.split_once("-per-").unwrap_or((unit, ""));
                if let Some(measure) = sanctioned(numerator) {
                    out.stem("measure-unit/");
                    out.push(measure);
                }
                if let Some(measure) = sanctioned(denominator) {
                    out.stem("per-measure-unit/");
                    out.push(measure);
                }
                match spec.get("unitDisplay") {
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
        match spec.get("useGrouping") {
            "false" => out.stem("group-off"),
            "min2" => out.stem("group-min2"),
            "always" => out.stem("group-on-aligned"),
            _ => {}
        }
        let accounting = spec.get("currencySign") == "accounting";
        match (spec.get("signDisplay"), accounting) {
            ("" | "auto", false) => {}
            ("never", _) => out.stem("sign-never"),
            ("always", false) => out.stem("sign-always"),
            ("always", true) => out.stem("sign-accounting-always"),
            ("exceptZero", false) => out.stem("sign-except-zero"),
            ("exceptZero", true) => out.stem("sign-accounting-except-zero"),
            ("negative", false) => out.stem("sign-negative"),
            ("negative", true) => out.stem("sign-accounting-negative"),
            (_, false) => out.stem("sign-auto"),
            (_, true) => out.stem("sign-accounting"),
        }
        (out, percent)
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    pub(crate) fn formatter(&self, locale: &Id) -> Result<Owned<UNumberFormatter>, Error> {
        Owned::opened(unumf_close, |status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                unumf_openForSkeletonAndLocale(self.0.as_ptr(), self.length(), locale.ptr(), status)
            }
        })
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    pub(crate) fn range(&self, locale: &Id) -> Result<Owned<UNumberRangeFormatter>, Error> {
        let mut error = ParseError {
            line: 0,
            offset: 0,
            pre: [0; 16],
            post: [0; 16],
        };
        Owned::opened(unumrf_close, |status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                unumrf_openForSkeletonWithCollapseAndIdentityFallback(
                    self.0.as_ptr(),
                    self.length(),
                    RANGE_COLLAPSE_AUTO,
                    IDENTITY_FALLBACK_APPROXIMATELY,
                    locale.ptr(),
                    &raw mut error,
                    status,
                )
            }
        })
    }
}

/// docs/spec/runtime/icu.yaml, Numbered
fn sanctioned(unit: &str) -> Option<&'static str> {
    let at = UNITS.binary_search_by_key(&unit, |&(name, _)| name).ok()?;
    UNITS.get(at).map(|&(_, measure)| measure)
}

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) struct Ranged {
    formatter: Lazy<(Id, Skeleton), Owned<UNumberRangeFormatter>>,
}

impl Ranged {
    pub(crate) const fn new(locale: Id, skeleton: Skeleton) -> Self {
        Self {
            formatter: Lazy::Unmade((locale, skeleton)),
        }
    }

    pub(crate) fn get(&mut self) -> Result<&Owned<UNumberRangeFormatter>, Error> {
        self.formatter
            .get(|(locale, skeleton)| skeleton.range(locale))
            .map(|formatter| &*formatter)
    }
}

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) struct Number {
    formatter: Owned<UNumberFormatter>,
    percent: &'static str,
    ranged: Ranged,
}

impl Number {
    fn open(
        tag: &str,
        spec: Spec<'_>,
        systems: &mut Systems,
        out: &mut Writer<'_>,
    ) -> Result<Self, Error> {
        let id = Id::tag(tag)?;
        let keyed = match spec.get("numberingSystem") {
            "" => None,
            system => Some(id.keyword(c"nu", system)?),
        };
        let resolved = keyed.as_ref().unwrap_or(&id);
        let nu = systems.number(resolved);
        out.text(nu);
        let (skeleton, percent) = Skeleton::of(spec, nu);
        let formatter = skeleton.formatter(resolved)?;
        Ok(Self {
            formatter,
            percent,
            ranged: Ranged::new(id, skeleton),
        })
    }
}

/// docs/spec/runtime/icu.yaml, Owned
pub(crate) struct Results {
    number: Lazy<(), Owned<UFormattedNumber>>,
    range: Lazy<(), Owned<UFormattedNumberRange>>,
}

impl Results {
    pub(crate) const fn new() -> Self {
        Self {
            number: Lazy::Unmade(()),
            range: Lazy::Unmade(()),
        }
    }

    /// docs/spec/runtime/icu.yaml, Owned
    pub(crate) fn format(
        &mut self,
        formatter: &Owned<UNumberFormatter>,
        value: Value<'_>,
    ) -> Result<&Owned<UFormattedNumber>, Error> {
        let result = self.number.get(|()| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            Owned::opened(unumf_closeResult, |status| unsafe {
                unumf_openResult(status)
            })
        })?;
        let mut status = 0;
        match value {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            Value::Double(value) => unsafe {
                unumf_formatDouble(formatter.ptr(), value, result.ptr(), &raw mut status);
            },
            // SAFETY: docs/spec/runtime/icu.yaml, Called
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
        Ok(result)
    }

    /// docs/spec/runtime/icu.yaml, Owned
    pub(crate) fn range(
        &mut self,
        formatter: &Owned<UNumberRangeFormatter>,
        ends: &Ends,
    ) -> Result<&Owned<UFormattedNumberRange>, Error> {
        let result = self.range.get(|()| {
            Owned::opened(unumrf_closeResult, |status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { unumrf_openResult(status) }
            })
        })?;
        let mut status = 0;
        match ends {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            &Ends::Doubles(start, end) => unsafe {
                unumrf_formatDoubleRange(
                    formatter.ptr(),
                    start,
                    end,
                    result.ptr(),
                    &raw mut status,
                );
            },
            Ends::Decimals(start, end) => {
                let (first, second) = (start.bytes(), end.bytes());
                // SAFETY: docs/spec/runtime/icu.yaml, Called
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
        Ok(result)
    }
}

/// docs/spec/runtime/icu.yaml, Numbered
pub(crate) struct Systems(Cache<(Chars, bool)>);

impl Systems {
    pub(crate) fn new() -> Self {
        Self(Cache::new())
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    pub(crate) fn of(&mut self, id: &Id) -> Result<(&[u8], bool), Error> {
        let at = self.0.index(&[id.bytes()], |_| {
            let system = Owned::opened(unumsys_close, |status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { unumsys_open(id.ptr(), status) }
            })?;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                Ok((
                    Chars::of(CStr::from_ptr(unumsys_getName(system.ptr())).to_bytes()),
                    unumsys_isAlgorithmic(system.ptr()) != 0,
                ))
            }
        })?;
        let (name, algorithmic) = self.0.get(at)?;
        Ok((name.bytes(), *algorithmic))
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    fn number(&mut self, id: &Id) -> &[u8] {
        match self.of(id) {
            Ok((name, false)) => name,
            _ => b"latn",
        }
    }
}

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) struct Numbers {
    cache: Cache<Number>,
    systems: Systems,
    results: Results,
    /// docs/spec/runtime/icu.yaml, Numbered
    exact: Lazy<(), Owned<UNumberFormatter>>,
}

impl Numbers {
    pub(crate) fn new() -> Self {
        Self {
            cache: Cache::new(),
            systems: Systems::new(),
            results: Results::new(),
            exact: Lazy::Unmade(()),
        }
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    fn ends(
        results: &mut Results,
        exact: &mut Lazy<(), Owned<UNumberFormatter>>,
        start: Value<'_>,
        end: Value<'_>,
    ) -> Result<Ends, Error> {
        Ok(match (start, end) {
            (Value::Double(start), Value::Double(end)) => Ends::Doubles(start, end),
            (start, end) => {
                let mut held = |value: Value<'_>| match value {
                    Value::Double(value) => Self::exact(results, exact, value),
                    Value::Decimal(text) => Ok(Chars::of(text)),
                };
                Ends::Decimals(held(start)?, held(end)?)
            }
        })
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    fn exact(
        results: &mut Results,
        exact: &mut Lazy<(), Owned<UNumberFormatter>>,
        value: f64,
    ) -> Result<Chars, Error> {
        if value.is_infinite() {
            return Ok(Chars::of(if value > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            }));
        }
        let formatter = exact.get(|()| {
            let mut skeleton = Skeleton::new();
            skeleton.stem("precision-unlimited");
            skeleton.formatter(&Id::tag("und")?)
        })?;
        let result = results.format(formatter, Value::Double(value))?;
        Chars::written(&mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { unumf_resultToDecimalNumber(result.ptr(), out, capacity, status) }
        })
    }
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Numbered
    #[inline(never)]
    pub fn number_open(&mut self, locale: &str, spec: &str) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let Numbers { cache, systems, .. } = &mut self.number;
        let at = cache.index(&[locale.as_bytes(), spec.as_bytes()], |out| {
            reader.with(|| Number::open(locale, Spec(spec), systems, out))?
        })?;
        Ok((at, cache.answer(at)?))
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    #[inline(never)]
    pub fn number_format(&mut self, at: u32, value: Value<'_>) -> Result<Bytes, Error> {
        let Numbers { cache, results, .. } = &mut self.number;
        let number = cache.get(at)?;
        let fields = &mut self.fields;
        self.reader.with(|| {
            let result = results.format(&number.formatter, value)?;
            let nan = matches!(value, Value::Double(value) if value.is_nan());
            parts(fields, number_value(result)?, number.percent, nan, None)
        })?
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    #[inline(never)]
    pub fn number_range(
        &mut self,
        at: u32,
        start: Value<'_>,
        end: Value<'_>,
    ) -> Result<Bytes, Error> {
        let Numbers {
            cache,
            results,
            exact,
            ..
        } = &mut self.number;
        let Number {
            percent, ranged, ..
        } = cache.get(at)?;
        let fields = &mut self.fields;
        self.reader.with(|| {
            let formatter = ranged.get()?;
            let ends = Numbers::ends(results, exact, start, end)?;
            let result = results.range(formatter, &ends)?;
            let ranges = Ranges::new(CATEGORY_NUMBER_RANGE_SPAN);
            parts(fields, range_value(result)?, percent, false, Some(ranges))
        })?
    }

    /// docs/spec/runtime/icu.yaml, Numbered
    #[inline(never)]
    pub fn currency_digits(&self, code: &str) -> Result<i32, Error> {
        let mut units = [0; 8];
        for (slot, unit) in units.iter_mut().zip(code.encode_utf16().take(7)) {
            *slot = unit;
        }
        self.reader.with(|| {
            let mut status = 0;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let digits = unsafe { ucurr_getDefaultFractionDigits(units.as_ptr(), &raw mut status) };
            if status > 0 { 2 } else { digits }
        })
    }
}

/// docs/spec/runtime/icu.yaml, Owned
pub(crate) fn number_value(result: &Owned<UFormattedNumber>) -> Result<Formatted<'_>, Error> {
    let mut status = 0;
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    let value = unsafe { unumf_resultAsValue(result.ptr(), &raw mut status) };
    check(status)?;
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    Ok(unsafe { Formatted::new(value) })
}

/// docs/spec/runtime/icu.yaml, Owned
pub(crate) fn range_value(result: &Owned<UFormattedNumberRange>) -> Result<Formatted<'_>, Error> {
    let mut status = 0;
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    let value = unsafe { unumrf_resultAsValue(result.ptr(), &raw mut status) };
    check(status)?;
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    Ok(unsafe { Formatted::new(value) })
}

/// docs/spec/runtime/icu.yaml, Flattened
fn parts(
    fields: &mut Fields,
    formatted: Formatted<'_>,
    percent: &'static str,
    nan: bool,
    mut ranges: Option<Ranges>,
) -> Result<Bytes, Error> {
    let text = formatted.text()?;
    let parts = fields.parts(formatted, text, None, ranges.as_mut())?;
    let mut answer = Bytes::default();
    emit(
        &mut answer.writer(),
        text,
        parts,
        ranges.as_ref(),
        &mut |out, part, units| {
            let kind = match part.field {
                PERCENT_FIELD => percent,
                _ => number_part(part, text, nan),
            };
            out.text(kind.as_bytes());
            out.units(units);
        },
    );
    Ok(answer)
}

/// docs/spec/runtime/icu.yaml, Numbered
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
