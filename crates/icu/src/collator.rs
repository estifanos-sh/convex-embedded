//! Collators (`glue/collator.cpp`, V8's `js-collator.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{c, call, Bytes, Cache, Error, Object, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_collator_open(
        tag: *const c_char,
        sensitivity: *const c_char,
        punctuation: i32,
        handle: *mut *mut c_void,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_collator_compare(
        handle: *const c_void,
        left: *const c_char,
        left_length: usize,
        right: *const c_char,
        right_length: usize,
    ) -> i32;
    fn icu_collator_close(handle: *mut c_void);
}

/// What a collator resolved to.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub ignore_punctuation: bool,
    pub numeric: bool,
    pub case_first: String,
    pub sensitivity: String,
}

struct Collation {
    object: Object,
    resolved: Resolved,
}

/// `Intl.Collator`'s collators.
pub struct Collators {
    reader: Rc<Reader>,
    cache: Cache<(String, String, i32), Collation>,
}

impl Collators {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The collator for `tag` (its `co`, `kn` and `kf` keywords resolved) at a sensitivity (or
    /// `""`), ignoring punctuation (`1`), not (`0`), or as the locale does (`-1`).
    pub fn open(&mut self, tag: &str, sensitivity: &str, punctuation: i32) -> Result<u32, Error> {
        let key = (tag.to_owned(), sensitivity.to_owned(), punctuation);
        let reader = &self.reader;
        self.cache.index(key, || {
            let (tag, sensitivity) = (c(tag), c(sensitivity));
            let mut handle = std::ptr::null_mut();
            let answer = call(reader, |answer| {
                // SAFETY: the strings are NUL-terminated; the glue writes the handle and the
                // answer it allocates.
                unsafe {
                    icu_collator_open(
                        tag.as_ptr().cast(),
                        sensitivity.as_ptr().cast(),
                        punctuation,
                        &raw mut handle,
                        answer,
                    )
                }
            })?;
            let object = Object::new(handle, icu_collator_close)?;
            let mut resolved = answer.strings();
            let mut next = || resolved.next().unwrap_or_default();
            let resolved = Resolved {
                ignore_punctuation: next() == "1",
                numeric: next() == "1",
                case_first: next().to_owned(),
                sensitivity: next().to_owned(),
            };
            Ok(Collation { object, resolved })
        })
    }

    /// What a collator resolved to.
    pub fn resolved(&self, collator: u32) -> Result<&Resolved, Error> {
        Ok(&self.cache.get(collator)?.resolved)
    }

    /// `-1`, `0` or `1`.
    pub fn compare(&self, collator: u32, left: &str, right: &str) -> Result<i32, Error> {
        let handle = self.cache.get(collator)?.object.ptr();
        self.reader.with(|| {
            // SAFETY: the handle is the glue's live collator; the strings live for the call.
            unsafe {
                icu_collator_compare(
                    handle,
                    left.as_ptr().cast(),
                    left.len(),
                    right.as_ptr().cast(),
                    right.len(),
                )
            }
        })
    }
}
