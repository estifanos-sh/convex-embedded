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
    fn icu_numbering_valid(name: *const c_char) -> i32;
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

    /// `IsValidNumberingSystem`.
    pub fn numbering_valid(&self, name: &str) -> Result<bool, Error> {
        let name = c(name);
        Ok(self.reader.with(|| {
            // SAFETY: the name is NUL-terminated.
            unsafe { icu_numbering_valid(name.as_ptr().cast()) }
        })? != 0)
    }
}
