//! Date formats (`glue/date.cpp`, V8's `js-date-time-format.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{c, call, Bytes, Cache, Error, Made, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_zone(name: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_time_separator(tag: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_cycle(tag: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_date_open(
        tag: *const c_char,
        tag_length: usize,
        spec: *const c_char,
        length: usize,
        handle: *mut *mut c_void,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_date_format(handle: *const c_void, ms: f64, answer: *mut Bytes) -> Status;
    fn icu_date_range(handle: *mut c_void, start: f64, end: f64, answer: *mut Bytes) -> Status;
    fn icu_date_close(handle: *mut c_void);
}

/// `Intl.DateTimeFormat`'s formatters.
pub struct Dates {
    reader: Rc<Reader>,
    cache: Cache<Made>,
}

impl Dates {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The id `resolvedOptions` answers for a time zone name, `""` for one V8 refuses.
    pub fn zone(&self, name: &str) -> Result<Bytes, Error> {
        let name = c(name);
        call(&self.reader, |answer| {
            // SAFETY: the name is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_zone(name.as_ptr().cast(), answer) }
        })
    }

    /// The separator `Intl.DurationFormat` joins clock fields with in a locale.
    pub fn time_separator(&self, tag: &str) -> Result<Bytes, Error> {
        let tag = c(tag);
        call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_time_separator(tag.as_ptr().cast(), answer) }
        })
    }

    /// The hour cycle (`h11`, `h12`, `h23` or `h24`) a locale's times use.
    pub fn cycle(&self, tag: &str) -> Result<Bytes, Error> {
        let tag = c(tag);
        call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_cycle(tag.as_ptr().cast(), answer) }
        })
    }

    /// The formatter for the locale `tag` (its calendar, numbering system and hour cycle the
    /// ones V8 resolved) and the shim's options string `spec`, and what it answered: its
    /// pattern, calendar, numbering system and the skeleton of its pattern.
    pub fn open(&mut self, tag: &str, spec: &str) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let at = self.cache.index(&(tag, spec), || {
            Made::open(reader, icu_date_close, |handle, answer| {
                // SAFETY: the strings live for the call; the glue writes the handle and the
                // answer it allocates.
                unsafe {
                    icu_date_open(
                        tag.as_ptr().cast(),
                        tag.len(),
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

    /// `formatToParts` of the instant `ms`: type and value of each part.
    pub fn format(&self, format: u32, ms: f64) -> Result<Bytes, Error> {
        let handle = self.cache.get(format)?.object.ptr();
        call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter.
            unsafe { icu_date_format(handle, ms, answer) }
        })
    }

    /// `formatRangeToParts` from `start` to `end`: type, value and source of each part.
    pub fn range(&self, format: u32, start: f64, end: f64) -> Result<Bytes, Error> {
        let handle = self.cache.get(format)?.object.ptr();
        call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter, which owns the interval format.
            unsafe { icu_date_range(handle, start, end, answer) }
        })
    }
}
