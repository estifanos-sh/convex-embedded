//! docs/spec/runtime/icu.yaml, Segmented

use std::ffi::c_char;

use crate::ffi::{Id, Owned, Status, UChar, opaque};
use crate::{Error, Icu, check, failed};

opaque!(UBreakIterator);

const DONE: i32 = -1;
const WORD_NONE_LIMIT: i32 = 100;

static EMPTY: [UChar; 1] = [0];

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn ubrk_open(
        kind: i32,
        locale: *const c_char,
        text: *const UChar,
        length: i32,
        status: *mut Status,
    ) -> *mut UBreakIterator;
    fn ubrk_close(iterator: *mut UBreakIterator);
    fn ubrk_setText(
        iterator: *mut UBreakIterator,
        text: *const UChar,
        length: i32,
        status: *mut Status,
    );
    fn ubrk_first(iterator: *mut UBreakIterator) -> i32;
    fn ubrk_next(iterator: *mut UBreakIterator) -> i32;
    fn ubrk_getRuleStatus(iterator: *mut UBreakIterator) -> i32;
}

/// docs/spec/runtime/icu.yaml, Segmented
#[derive(Clone, Copy)]
pub(crate) enum Granularity {
    Character = 0,
    Word = 1,
    Sentence = 3,
}

impl Granularity {
    const fn decode(granularity: i32) -> Self {
        match granularity {
            1 => Self::Word,
            2 => Self::Sentence,
            _ => Self::Character,
        }
    }
}

pub(crate) struct Segmenter {
    iterator: Owned<UBreakIterator>,
    granularity: Granularity,
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Segmented
    #[inline(never)]
    pub fn segmenter_open(&mut self, locale: &str, granularity: i32) -> Result<u32, Error> {
        let reader = &self.reader;
        let granularity = Granularity::decode(granularity);
        let kind = granularity as i32;
        let key = kind.to_le_bytes();
        self.segment.index(&[locale.as_bytes(), &key[..1]], |_| {
            reader.with(|| {
                let id = Id::tag(locale)?;
                let iterator = Owned::opened(ubrk_close, |status| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    unsafe { ubrk_open(kind, id.ptr(), std::ptr::null(), 0, status) }
                })?;
                Ok(Segmenter {
                    iterator,
                    granularity,
                })
            })?
        })
    }

    /// docs/spec/runtime/icu.yaml, Segmented
    #[inline(never)]
    pub fn segments(&mut self, at: u32, units: &[u16]) -> Result<Vec<u32>, Error> {
        let Segmenter {
            iterator,
            granularity,
        } = self.segment.get(at)?;
        let length = i32::try_from(units.len()).map_err(|_| failed(-1))?;
        let it = iterator.ptr();
        let words = matches!(granularity, Granularity::Word);
        self.reader.with(|| {
            let mut status = 0;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { ubrk_setText(it, units.as_ptr(), length, &raw mut status) };
            check(status)?;
            let mut answer = Vec::new();
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let mut start = unsafe { ubrk_first(it) };
            loop {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                let end = unsafe { ubrk_next(it) };
                if end == DONE {
                    break;
                }
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                let word = words && unsafe { ubrk_getRuleStatus(it) } >= WORD_NONE_LIMIT;
                answer.extend([start.cast_unsigned(), u32::from(word)]);
                start = end;
            }
            answer.push(length.cast_unsigned());
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { ubrk_setText(it, EMPTY.as_ptr(), 0, &raw mut status) };
            Ok(answer)
        })?
    }
}
