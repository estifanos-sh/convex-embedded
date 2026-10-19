//! Collators (`glue/collator.cpp`, V8's `js-collator.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{Bytes, Cache, Error, Made, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_collator_open(
        tag: *const c_char,
        tag_length: usize,
        spec: *const c_char,
        length: usize,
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

/// `Intl.Collator`'s collators.
pub struct Collators {
    reader: Rc<Reader>,
    cache: Cache<Made>,
}

impl Collators {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The collator for `tag` (its `co`, `kn` and `kf` keywords resolved) and the shim's options
    /// string `spec`, and what it resolved to: whether it ignores punctuation, whether it is
    /// numeric, its case first and its sensitivity.
    pub fn open(&mut self, tag: &str, spec: &str) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let at = self.cache.index(&(tag, spec), || {
            Made::open(reader, icu_collator_close, |handle, answer| {
                // SAFETY: the strings live for the call; the glue writes the handle and the
                // answer it allocates.
                unsafe {
                    icu_collator_open(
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
