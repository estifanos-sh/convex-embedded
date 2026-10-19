//! Number formatters (`glue/number.cpp`, V8's `js-number-format.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{c, call, Bytes, Cache, Error, Made, Status};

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

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_number_open(
        locale: *const c_char,
        locale_length: usize,
        spec: *const c_char,
        length: usize,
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

/// `Intl.NumberFormat`'s formatters.
pub struct Numbers {
    reader: Rc<Reader>,
    cache: Cache<Made>,
}

impl Numbers {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The formatter for the resolved `locale` and the shim's options string `spec`, and what it
    /// answered: its numbering system.
    pub fn open(&mut self, locale: &str, spec: &str) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let at = self.cache.index(&(locale, spec), || {
            Made::open(reader, icu_number_close, |handle, answer| {
                // SAFETY: the strings live for the call; the glue writes the handle and the
                // answer it allocates.
                unsafe {
                    icu_number_open(
                        locale.as_ptr().cast(),
                        locale.len(),
                        spec.as_ptr().cast(),
                        spec.len(),
                        handle,
                        answer,
                    )
                }
            })
        })?;
        Ok((at, self.cache.get(at)?.answer.bytes()))
    }

    /// `formatToParts`: type and value of each part.
    pub fn format(&self, formatter: u32, value: Value<'_>) -> Result<Bytes, Error> {
        let handle = self.cache.get(formatter)?.object.ptr();
        let (number, decimal, length) = value.parts();
        call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter and the decimal string lives for
            // the call.
            unsafe { icu_number_format(handle, number, decimal, length, answer) }
        })
    }

    /// `formatRangeToParts`: type, value and source of each part.
    pub fn range(&self, formatter: u32, start: Value<'_>, end: Value<'_>) -> Result<Bytes, Error> {
        let handle = self.cache.get(formatter)?.object.ptr();
        let (x, x_decimal, x_length) = start.parts();
        let (y, y_decimal, y_length) = end.parts();
        call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter, which the range formatter it
            // keeps belongs to, and the decimal strings live for the call.
            unsafe {
                icu_number_range(
                    handle, x, x_decimal, x_length, y, y_decimal, y_length, answer,
                )
            }
        })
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
