//! Locales (`glue/locale.cpp`, V8's `intl-objects.cc`): canonical tags, each service's available
//! locales, and the extension values ICU accepts.

use std::ffi::c_char;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use crate::data::Reader;
use crate::{c, call, Bytes, Error, Status};

/// A service whose available locales V8 resolves against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum Service {
    Collator = 1,
    Number = 2,
    Date = 4,
    Plural = 8,
    List = 16,
    Segmenter = 32,
}

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_canonical(text: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_available(service: i32, candidate: *const c_char) -> i32;
    fn icu_valid(key: *const c_char, value: *const c_char, base: *const c_char) -> i32;
    fn icu_likely(tag: *const c_char, minimize: i32, answer: *mut Bytes) -> Status;
    fn icu_keywords(kind: i32, tag: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_numbering(tag: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_zones(region: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_direction(tag: *const c_char) -> i32;
    fn icu_week(tag: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_values(kind: i32, answer: *mut Bytes) -> Status;
}

/// What `Intl.supportedValuesOf` lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Values {
    Calendar = 0,
    Collation = 1,
    Currency = 2,
    NumberingSystem = 3,
    TimeZone = 4,
    Unit = 5,
}

/// The keyword values `Intl.Locale` lists for a locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Keywords {
    Calendars = 0,
    Collations = 1,
}

/// Locale identifiers, each service's membership answers kept once found.
pub struct Locales {
    reader: Rc<Reader>,
    available: FxHashMap<(Service, String), bool>,
}

impl Locales {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            available: FxHashMap::default(),
        }
    }

    /// The canonical form of a structurally valid language tag, or `None` where V8 throws
    /// (`ValidateAndCanonicalizeUnicodeLocaleId` past its structural check).
    pub fn canonical(&self, tag: &str) -> Result<Option<String>, Error> {
        let tag = c(tag);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_canonical(tag.as_ptr().cast(), answer) }
        })?;
        Ok(answer
            .strings()
            .next()
            .filter(|canonical| !canonical.is_empty())
            .map(str::to_owned))
    }

    /// `BestAvailableLocale`: the longest prefix of `tag` (a tag without extensions) in every
    /// service's available locales, or `None`.
    pub fn available(&mut self, services: &[Service], tag: &str) -> Result<Option<String>, Error> {
        let mut candidate = tag;
        loop {
            let mut every = true;
            for &service in services {
                every = every && self.member(service, candidate)?;
            }
            if every {
                return Ok(Some(candidate.to_owned()));
            }
            let Some(mut at) = candidate.rfind('-') else {
                return Ok(None);
            };
            if at >= 2 && candidate.as_bytes().get(at - 2) == Some(&b'-') {
                at -= 2;
            }
            candidate = candidate.get(..at).unwrap_or_default();
        }
    }

    fn member(&mut self, service: Service, candidate: &str) -> Result<bool, Error> {
        let key = (service, candidate.to_owned());
        if let Some(&member) = self.available.get(&key) {
            return Ok(member);
        }
        let text = c(candidate);
        let member = self.reader.with(|| {
            // SAFETY: the candidate is NUL-terminated.
            unsafe { icu_available(service as i32, text.as_ptr().cast()) }
        })? != 0;
        self.available.insert(key, member);
        Ok(member)
    }

    /// Whether ICU accepts `value` for the Unicode extension `key` (`nu`, `ca` or `co`) of the
    /// locale `base`.
    pub fn valid(&self, key: &str, value: &str, base: &str) -> Result<bool, Error> {
        let (key, value, base) = (c(key), c(value), c(base));
        Ok(self.reader.with(|| {
            // SAFETY: the strings are NUL-terminated.
            unsafe {
                icu_valid(
                    key.as_ptr().cast(),
                    value.as_ptr().cast(),
                    base.as_ptr().cast(),
                )
            }
        })? != 0)
    }

    /// `Intl.Locale.prototype.maximize` (or `minimize`) of a tag: the likely subtags added to it
    /// or removed from it.
    pub fn likely(&self, tag: &str, minimize: bool) -> Result<String, Error> {
        let tag = c(tag);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_likely(tag.as_ptr().cast(), i32::from(minimize), answer) }
        })?;
        Ok(first(&answer))
    }

    /// The calendars or collations in common use where a locale is.
    pub fn keywords(&self, kind: Keywords, tag: &str) -> Result<Vec<String>, Error> {
        let tag = c(tag);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_keywords(kind as i32, tag.as_ptr().cast(), answer) }
        })?;
        Ok(all(&answer))
    }

    /// The numbering system a locale writes numbers in.
    pub fn numbering(&self, tag: &str) -> Result<String, Error> {
        let tag = c(tag);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_numbering(tag.as_ptr().cast(), answer) }
        })?;
        Ok(first(&answer))
    }

    /// The canonical time zones of a region, sorted.
    pub fn zones(&self, region: &str) -> Result<Vec<String>, Error> {
        let region = c(region);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the region is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_zones(region.as_ptr().cast(), answer) }
        })?;
        Ok(all(&answer))
    }

    /// Whether a locale is written right to left.
    pub fn right_to_left(&self, tag: &str) -> Result<bool, Error> {
        let tag = c(tag);
        Ok(self.reader.with(|| {
            // SAFETY: the tag is NUL-terminated.
            unsafe { icu_direction(tag.as_ptr().cast()) }
        })? != 0)
    }

    /// A locale's first day of the week, then its weekend days, `1` Monday to `7` Sunday.
    pub fn week(&self, tag: &str) -> Result<Vec<i32>, Error> {
        let tag = c(tag);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_week(tag.as_ptr().cast(), answer) }
        })?;
        Ok(answer
            .strings()
            .filter_map(|day| day.parse().ok())
            .collect())
    }

    /// `Intl.supportedValuesOf`, sorted.
    pub fn values(&self, kind: Values) -> Result<Vec<String>, Error> {
        let answer = call(&self.reader, |answer| {
            // SAFETY: the glue writes the answer it allocates.
            unsafe { icu_values(kind as i32, answer) }
        })?;
        Ok(all(&answer))
    }
}

fn first(answer: &Bytes) -> String {
    answer.strings().next().unwrap_or_default().to_owned()
}

fn all(answer: &Bytes) -> Vec<String> {
    answer.strings().map(str::to_owned).collect()
}
