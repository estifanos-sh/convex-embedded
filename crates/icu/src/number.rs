//! Number formatters (`glue/number.cpp`, V8's `js-number-format.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{c, call, Bytes, Cache, Error, Object, Status};

/// How a formatter rounds: ECMA-402's digit options, resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct Digits {
    pub min_integer: i32,
    pub min_fraction: i32,
    pub max_fraction: i32,
    pub min_significant: i32,
    pub max_significant: i32,
    pub increment: i32,
    pub rounding: Rounding,
    pub mode: Mode,
    /// `trailingZeroDisplay: "stripIfInteger"`.
    pub strip: bool,
}

/// `[[RoundingType]]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Rounding {
    Fraction,
    Significant,
    MorePrecision,
    LessPrecision,
}

/// `roundingMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Mode {
    Ceil,
    Floor,
    Expand,
    Trunc,
    HalfCeil,
    HalfFloor,
    HalfExpand,
    HalfTrunc,
    HalfEven,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Style {
    Decimal,
    Percent,
    Currency,
    Unit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CurrencyDisplay {
    Symbol,
    Code,
    Name,
    NarrowSymbol,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum UnitDisplay {
    Short,
    Narrow,
    Long,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Notation {
    Standard,
    Scientific,
    Engineering,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CompactDisplay {
    Short,
    Long,
}

/// `useGrouping`, where `Auto` leaves ICU's own strategy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Grouping {
    Auto,
    Off,
    Min2,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SignDisplay {
    Auto,
    Never,
    Always,
    ExceptZero,
    Negative,
}

/// A number formatter's resolved options: what V8 hands ICU's `NumberFormatter` settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct Options {
    pub digits: Digits,
    pub style: Style,
    pub currency_display: CurrencyDisplay,
    /// `currencySign: "accounting"`.
    pub accounting: bool,
    pub unit_display: UnitDisplay,
    pub notation: Notation,
    pub compact_display: CompactDisplay,
    pub grouping: Grouping,
    pub sign: SignDisplay,
    /// The upper-case ISO 4217 code, NUL-terminated, for the currency style.
    pub currency: [u8; 4],
    /// The well-formed unit identifier, NUL-terminated, for the unit style.
    pub unit: [u8; 64],
}

/// A number the way ECMA-402's `ToIntlMathematicalValue` hands it on: a `Number`, or the exact
/// decimal string of a `BigInt` or a numeric string.
#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    Double(f64),
    Decimal(&'a str),
}

impl Value<'_> {
    fn parts(self) -> (f64, *const c_char, usize) {
        match self {
            Self::Double(value) => (value, std::ptr::null(), 0),
            Self::Decimal(text) => (0.0, text.as_ptr().cast(), text.len()),
        }
    }
}

/// A part of a formatted number or range: its `formatToParts` type, its text, and for a range
/// its source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub kind: String,
    pub value: String,
    pub source: Option<String>,
}

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_number_open(
        locale: *const c_char,
        system: *const c_char,
        options: *const Options,
        handle: *mut *mut c_void,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_number_format(
        handle: *const c_void,
        value: f64,
        decimal: *const c_char,
        length: usize,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_number_range(
        handle: *mut c_void,
        start: f64,
        start_decimal: *const c_char,
        start_length: usize,
        end: f64,
        end_decimal: *const c_char,
        end_length: usize,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_number_close(handle: *mut c_void);
    fn icu_currency_digits(code: *const c_char) -> i32;
}

struct Formatter {
    object: Object,
    numbering: String,
}

/// `Intl.NumberFormat`'s formatters.
pub struct Numbers {
    reader: Rc<Reader>,
    cache: Cache<(String, String, Options), Formatter>,
}

impl Numbers {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The formatter for the resolved `locale`, the numbering system `system` the options chose
    /// (or `""`), and `options`.
    pub fn open(&mut self, locale: &str, system: &str, options: &Options) -> Result<u32, Error> {
        let key = (locale.to_owned(), system.to_owned(), *options);
        let reader = &self.reader;
        self.cache.index(key, || {
            let (locale, system) = (c(locale), c(system));
            let mut handle = std::ptr::null_mut();
            let answer = call(reader, |answer| {
                // SAFETY: the strings are NUL-terminated and the options live for the call; the
                // glue writes the handle and the answer it allocates.
                unsafe {
                    icu_number_open(
                        locale.as_ptr().cast(),
                        system.as_ptr().cast(),
                        options,
                        &raw mut handle,
                        answer,
                    )
                }
            })?;
            let object = Object::new(handle, icu_number_close)?;
            let numbering = answer.strings().next().unwrap_or("latn").to_owned();
            Ok(Formatter { object, numbering })
        })
    }

    /// The numbering system a formatter writes digits in.
    pub fn numbering(&self, formatter: u32) -> Result<&str, Error> {
        Ok(&self.cache.get(formatter)?.numbering)
    }

    /// `formatToParts`.
    pub fn format(&self, formatter: u32, value: Value<'_>) -> Result<Vec<Part>, Error> {
        let handle = self.cache.get(formatter)?.object.ptr();
        let (number, decimal, length) = value.parts();
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter and the decimal string lives for
            // the call.
            unsafe { icu_number_format(handle, number, decimal, length, answer) }
        })?;
        Ok(pairs(&answer))
    }

    /// `formatRangeToParts`.
    pub fn range(
        &self,
        formatter: u32,
        start: Value<'_>,
        end: Value<'_>,
    ) -> Result<Vec<Part>, Error> {
        let handle = self.cache.get(formatter)?.object.ptr();
        let (x, x_decimal, x_length) = start.parts();
        let (y, y_decimal, y_length) = end.parts();
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter, which the range formatter it
            // keeps belongs to, and the decimal strings live for the call.
            unsafe {
                icu_number_range(
                    handle, x, x_decimal, x_length, y, y_decimal, y_length, answer,
                )
            }
        })?;
        Ok(triples(&answer))
    }

    /// The fraction digits ISO 4217 gives an upper-case currency code, or 2 (`CurrencyDigits`).
    pub fn currency_digits(&self, code: &str) -> Result<i32, Error> {
        let code = c(code);
        self.reader.with(|| {
            // SAFETY: the code is NUL-terminated.
            unsafe { icu_currency_digits(code.as_ptr().cast()) }
        })
    }
}

fn pairs(answer: &Bytes) -> Vec<Part> {
    let mut strings = answer.strings();
    let mut out = Vec::new();
    while let (Some(kind), Some(value)) = (strings.next(), strings.next()) {
        out.push(Part {
            kind: kind.to_owned(),
            value: value.to_owned(),
            source: None,
        });
    }
    out
}

fn triples(answer: &Bytes) -> Vec<Part> {
    let mut strings = answer.strings();
    let mut out = Vec::new();
    while let (Some(kind), Some(value), Some(source)) =
        (strings.next(), strings.next(), strings.next())
    {
        out.push(Part {
            kind: kind.to_owned(),
            value: value.to_owned(),
            source: Some(source.to_owned()),
        });
    }
    out
}
