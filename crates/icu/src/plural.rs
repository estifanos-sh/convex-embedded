//! Plural rules (`glue/number.cpp`, V8's `js-plural-rules.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::number::Options;
use crate::{c, call, failed, Bytes, Cache, Error, Object, Status};

/// A plural category, as `select` answers it.
const CATEGORIES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_plural_open(
        locale: *const c_char,
        ordinal: u8,
        options: *const Options,
        handle: *mut *mut c_void,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_plural_select(handle: *const c_void, value: f64, answer: *mut Bytes) -> Status;
    fn icu_plural_range(handle: *mut c_void, start: f64, end: f64, answer: *mut Bytes) -> Status;
    fn icu_plural_close(handle: *mut c_void);
}

struct Rules {
    object: Object,
    categories: Vec<&'static str>,
}

/// `Intl.PluralRules`' rules.
pub struct Plurals {
    reader: Rc<Reader>,
    cache: Cache<(String, bool, Options), Rules>,
}

impl Plurals {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The rules for the resolved `locale`, cardinal or `ordinal`, rounding as `options` says
    /// (their notation and digits; the rest is a number formatter's).
    pub fn open(&mut self, locale: &str, ordinal: bool, options: &Options) -> Result<u32, Error> {
        let key = (locale.to_owned(), ordinal, *options);
        let reader = &self.reader;
        self.cache.index(key, || {
            let locale = c(locale);
            let mut handle = std::ptr::null_mut();
            let answer = call(reader, |answer| {
                // SAFETY: the locale is NUL-terminated and the options live for the call; the
                // glue writes the handle and the answer it allocates.
                unsafe {
                    icu_plural_open(
                        locale.as_ptr().cast(),
                        u8::from(ordinal),
                        options,
                        &raw mut handle,
                        answer,
                    )
                }
            })?;
            let object = Object::new(handle, icu_plural_close)?;
            let categories = answer.strings().filter_map(category).collect();
            Ok(Rules { object, categories })
        })
    }

    /// The categories the rules use, in V8's order.
    pub fn categories(&self, rules: u32) -> Result<&[&'static str], Error> {
        Ok(&self.cache.get(rules)?.categories)
    }

    pub fn select(&self, rules: u32, value: f64) -> Result<&'static str, Error> {
        let handle = self.cache.get(rules)?.object.ptr();
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live rules.
            unsafe { icu_plural_select(handle, value, answer) }
        })?;
        one(&answer)
    }

    pub fn range(&self, rules: u32, start: f64, end: f64) -> Result<&'static str, Error> {
        let handle = self.cache.get(rules)?.object.ptr();
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live rules, which own the range formatter.
            unsafe { icu_plural_range(handle, start, end, answer) }
        })?;
        one(&answer)
    }
}

fn category(name: &str) -> Option<&'static str> {
    CATEGORIES.into_iter().find(|known| *known == name)
}

fn one(answer: &Bytes) -> Result<&'static str, Error> {
    answer
        .strings()
        .next()
        .and_then(category)
        .ok_or_else(|| failed(-1))
}
