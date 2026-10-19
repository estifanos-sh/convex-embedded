//! Plural rules (`glue/number.cpp`, V8's `js-plural-rules.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{call, Bytes, Cache, Error, Made, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_plural_open(
        locale: *const c_char,
        locale_length: usize,
        ordinal: u8,
        spec: *const c_char,
        length: usize,
        handle: *mut *mut c_void,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_plural_select(handle: *const c_void, value: f64, answer: *mut Bytes) -> Status;
    fn icu_plural_range(handle: *mut c_void, start: f64, end: f64, answer: *mut Bytes) -> Status;
    fn icu_plural_close(handle: *mut c_void);
}

/// `Intl.PluralRules`' rules.
pub struct Plurals {
    reader: Rc<Reader>,
    cache: Cache<Made>,
}

impl Plurals {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The rules for the resolved `locale`, cardinal or `ordinal`, rounding as the shim's
    /// options string `spec` says, and what they answered: their categories in V8's order.
    pub fn open(&mut self, locale: &str, ordinal: bool, spec: &str) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let at = self.cache.index(&(locale, ordinal, spec), || {
            Made::open(reader, icu_plural_close, |handle, answer| {
                // SAFETY: the strings live for the call; the glue writes the handle and the
                // answer it allocates.
                unsafe {
                    icu_plural_open(
                        locale.as_ptr().cast(),
                        locale.len(),
                        u8::from(ordinal),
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

    /// The category of `value`.
    pub fn select(&self, rules: u32, value: f64) -> Result<Bytes, Error> {
        let handle = self.cache.get(rules)?.object.ptr();
        call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live rules.
            unsafe { icu_plural_select(handle, value, answer) }
        })
    }

    /// The category of the range from `start` to `end`.
    pub fn range(&self, rules: u32, start: f64, end: f64) -> Result<Bytes, Error> {
        let handle = self.cache.get(rules)?.object.ptr();
        call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live rules, which own the range formatter.
            unsafe { icu_plural_range(handle, start, end, answer) }
        })
    }
}
