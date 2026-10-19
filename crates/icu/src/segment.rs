//! Segmenters (`glue/segment.cpp`, V8's `js-segmenter.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{call, Bytes, Cache, Error, Object, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_segmenter_open(
        tag: *const c_char,
        tag_length: usize,
        granularity: i32,
        handle: *mut *mut c_void,
    ) -> Status;
    fn icu_segmenter_segments(
        handle: *mut c_void,
        units: *const u16,
        length: i32,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_segmenter_close(handle: *mut c_void);
}

/// `Intl.Segmenter`'s break iterators.
pub struct Segmenters {
    reader: Rc<Reader>,
    cache: Cache<Object>,
}

impl Segmenters {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The iterator for the resolved `locale`: granularity `0` grapheme, `1` word, `2` sentence.
    pub fn open(&mut self, locale: &str, granularity: i32) -> Result<u32, Error> {
        let reader = &self.reader;
        self.cache.index(&(locale, granularity), || {
            let mut handle = std::ptr::null_mut();
            call(reader, |_| {
                // SAFETY: the locale lives for the call; the glue writes the handle.
                unsafe {
                    icu_segmenter_open(
                        locale.as_ptr().cast(),
                        locale.len(),
                        granularity,
                        &raw mut handle,
                    )
                }
            })?;
            Object::new(handle, icu_segmenter_close)
        })
    }

    /// The segments of `units`, flat as the decimal strings of each start and whether it is
    /// word-like (`1`), then the length.
    pub fn segments(&self, segmenter: u32, units: &[u16]) -> Result<Bytes, Error> {
        let handle = self.cache.get(segmenter)?.ptr();
        let length = i32::try_from(units.len()).map_err(|_| crate::failed(-1))?;
        call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live iterator and the units live for the call.
            unsafe { icu_segmenter_segments(handle, units.as_ptr(), length, answer) }
        })
    }
}
