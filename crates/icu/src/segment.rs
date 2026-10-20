//! Segmenters (V8's `js-segmenter.cc` and `js-segments.cc`): the boundaries of a string, and
//! whether each word segment is word-like.

use std::ffi::c_char;
use std::rc::Rc;

use crate::data::Reader;
use crate::{check, failed, opaque, Bytes, Cache, Error, Id, Owned, Status, UChar};

opaque!(UBreakIterator);

const CHARACTER: i32 = 0;
const WORD: i32 = 1;
const SENTENCE: i32 = 3;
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

struct Segmenter {
    iterator: Owned<UBreakIterator>,
    words: bool,
}

/// `Intl.Segmenter`'s break iterators.
pub struct Segmenters {
    cache: Cache<Segmenter>,
    reader: Rc<Reader>,
}

impl Segmenters {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The break iterator for the resolved `locale`: granularity `0` grapheme, `1` word, `2`
    /// sentence.
    #[inline(never)]
    pub fn open(&mut self, locale: &str, granularity: i32) -> Result<u32, Error> {
        let reader = &self.reader;
        let kind = match granularity {
            1 => WORD,
            2 => SENTENCE,
            _ => CHARACTER,
        };
        let key = kind.to_le_bytes();
        self.cache.index(&[locale.as_bytes(), &key[..1]], |_| {
            reader.with(|| {
                let id = Id::tag(locale)?;
                let mut status = 0;
                // SAFETY: the id is NUL-terminated; the iterator starts on no text.
                let made =
                    unsafe { ubrk_open(kind, id.ptr(), std::ptr::null(), 0, &raw mut status) };
                Ok(Segmenter {
                    iterator: Owned::new(made, status, ubrk_close)?,
                    words: kind == WORD,
                })
            })?
        })
    }

    /// The segments of `units` (UTF-16): each start and whether it is word-like, then the length.
    #[inline(never)]
    pub fn segments(&self, segmenter: u32, units: &[u16]) -> Result<Bytes, Error> {
        let Segmenter { iterator, words } = self.cache.get(segmenter)?;
        let length = i32::try_from(units.len()).map_err(|_| failed(-1))?;
        let it = iterator.ptr();
        self.reader.with(|| {
            let mut status = 0;
            // SAFETY: the iterator reads `units` in place until it is set to no text again below,
            // before `units` is released.
            unsafe { ubrk_setText(it, units.as_ptr(), length, &raw mut status) };
            check(status)?;
            let mut answer = Bytes::default();
            let mut out = answer.writer();
            // SAFETY: the iterator is live and holds `units`.
            let mut start = unsafe { ubrk_first(it) };
            loop {
                // SAFETY: as above.
                let end = unsafe { ubrk_next(it) };
                if end == DONE {
                    break;
                }
                out.number(i64::from(start));
                // SAFETY: as above.
                let word = *words && unsafe { ubrk_getRuleStatus(it) } >= WORD_NONE_LIMIT;
                out.text(if word { b"1" } else { b"0" });
                start = end;
            }
            out.number(i64::from(length));
            // SAFETY: as above; the iterator holds the empty static text after this.
            unsafe { ubrk_setText(it, EMPTY.as_ptr(), 0, &raw mut status) };
            Ok(answer)
        })?
    }
}
