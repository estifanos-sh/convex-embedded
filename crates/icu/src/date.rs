//! Date formats (`glue/date.cpp`, V8's `js-date-time-format.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{c, call, Bytes, Cache, Error, Object, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_zone(name: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_time_separator(tag: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_cycle(tag: *const c_char, answer: *mut Bytes) -> Status;
    fn icu_date_open(
        tag: *const c_char,
        skeleton: *const c_char,
        date_style: i32,
        time_style: i32,
        cycle: *const c_char,
        zone: *const c_char,
        simple: u8,
        handle: *mut *mut c_void,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_date_format(handle: *const c_void, ms: f64, answer: *mut Bytes) -> Status;
    fn icu_date_range(handle: *mut c_void, start: f64, end: f64, answer: *mut Bytes) -> Status;
    fn icu_date_close(handle: *mut c_void);
}

/// How a formatter is chosen: by a skeleton, or by styles (`0` full to `3` short).
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Spec {
    pub skeleton: String,
    pub date_style: i32,
    pub time_style: i32,
    pub cycle: String,
    pub zone: String,
    pub simple: bool,
}

/// What a formatter resolved to.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub pattern: String,
    pub calendar: String,
    pub numbering: String,
    pub skeleton: String,
}

/// A part of a formatted date, and the side of a range it belongs to.
pub struct Part {
    pub kind: String,
    pub value: String,
    pub source: Option<String>,
}

struct Format {
    object: Object,
    resolved: Resolved,
}

/// `Intl.DateTimeFormat`'s formatters.
pub struct Dates {
    reader: Rc<Reader>,
    cache: Cache<(String, Spec), Format>,
}

impl Dates {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The id `resolvedOptions` answers for a time zone name, or `None` for one V8 refuses.
    pub fn zone(&self, name: &str) -> Result<Option<String>, Error> {
        let name = c(name);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the name is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_zone(name.as_ptr().cast(), answer) }
        })?;
        Ok(answer
            .strings()
            .next()
            .filter(|id| !id.is_empty())
            .map(str::to_owned))
    }

    /// The separator `Intl.DurationFormat` joins clock fields with in a locale.
    pub fn time_separator(&self, tag: &str) -> Result<String, Error> {
        let tag = c(tag);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_time_separator(tag.as_ptr().cast(), answer) }
        })?;
        Ok(answer.strings().next().unwrap_or(":").to_owned())
    }

    /// The hour cycle (`h11`, `h12`, `h23` or `h24`) a locale's times use.
    pub fn cycle(&self, tag: &str) -> Result<String, Error> {
        let tag = c(tag);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the tag is NUL-terminated; the glue writes the answer it allocates.
            unsafe { icu_cycle(tag.as_ptr().cast(), answer) }
        })?;
        Ok(answer.strings().next().unwrap_or_default().to_owned())
    }

    /// The formatter for the locale `tag` (its calendar, numbering system and hour cycle the
    /// ones V8 resolved) and `spec`.
    pub fn open(&mut self, tag: &str, spec: &Spec) -> Result<u32, Error> {
        let key = (tag.to_owned(), spec.clone());
        let reader = &self.reader;
        self.cache.index(key, || {
            let (tag, skeleton, cycle, zone) =
                (c(tag), c(&spec.skeleton), c(&spec.cycle), c(&spec.zone));
            let mut handle = std::ptr::null_mut();
            let answer = call(reader, |answer| {
                // SAFETY: the strings are NUL-terminated; the glue writes the handle and the
                // answer it allocates.
                unsafe {
                    icu_date_open(
                        tag.as_ptr().cast(),
                        skeleton.as_ptr().cast(),
                        spec.date_style,
                        spec.time_style,
                        cycle.as_ptr().cast(),
                        zone.as_ptr().cast(),
                        u8::from(spec.simple),
                        &raw mut handle,
                        answer,
                    )
                }
            })?;
            let object = Object::new(handle, icu_date_close)?;
            let mut strings = answer.strings();
            let mut next = || strings.next().unwrap_or_default().to_owned();
            let resolved = Resolved {
                pattern: next(),
                calendar: next(),
                numbering: next(),
                skeleton: next(),
            };
            Ok(Format { object, resolved })
        })
    }

    /// What a formatter resolved to.
    pub fn resolved(&self, format: u32) -> Result<&Resolved, Error> {
        Ok(&self.cache.get(format)?.resolved)
    }

    /// `formatToParts` of the instant `ms`.
    pub fn format(&self, format: u32, ms: f64) -> Result<Vec<Part>, Error> {
        let handle = self.cache.get(format)?.object.ptr();
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter.
            unsafe { icu_date_format(handle, ms, answer) }
        })?;
        let mut strings = answer.strings();
        let mut out = Vec::new();
        while let (Some(kind), Some(value)) = (strings.next(), strings.next()) {
            out.push(Part {
                kind: kind.to_owned(),
                value: value.to_owned(),
                source: None,
            });
        }
        Ok(out)
    }

    /// `formatRangeToParts` from `start` to `end`.
    pub fn range(&self, format: u32, start: f64, end: f64) -> Result<Vec<Part>, Error> {
        let handle = self.cache.get(format)?.object.ptr();
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter, which owns the interval format.
            unsafe { icu_date_range(handle, start, end, answer) }
        })?;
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
        Ok(out)
    }
}
