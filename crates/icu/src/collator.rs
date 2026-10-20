//! Collators (V8's `js-collator.cc`, `JSCollator::New`): the collator of the resolved locale, its
//! attributes set from the options and read back as `resolvedOptions` reads them.

use std::ffi::c_char;
use std::rc::Rc;

use crate::data::Reader;
use crate::{check, opaque, Cache, Error, Id, Owned, Spec, Status, Writer};

opaque!(UCollator);

const PRIMARY: i32 = 0;
const SECONDARY: i32 = 1;
const TERTIARY: i32 = 2;
const DEFAULT: i32 = -1;
const OFF: i32 = 16;
const ON: i32 = 17;
const SHIFTED: i32 = 20;
const LOWER_FIRST: i32 = 24;
const UPPER_FIRST: i32 = 25;

const ALTERNATE_HANDLING: i32 = 1;
const CASE_FIRST: i32 = 2;
const CASE_LEVEL: i32 = 3;
const NUMERIC_COLLATION: i32 = 7;

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn ucol_open(locale: *const c_char, status: *mut Status) -> *mut UCollator;
    fn ucol_close(collator: *mut UCollator);
    fn ucol_setStrength(collator: *mut UCollator, strength: i32);
    fn ucol_getStrength(collator: *const UCollator) -> i32;
    fn ucol_setAttribute(collator: *mut UCollator, attribute: i32, value: i32, status: *mut Status);
    fn ucol_getAttribute(collator: *const UCollator, attribute: i32, status: *mut Status) -> i32;
    fn ucol_strcollUTF8(
        collator: *const UCollator,
        left: *const c_char,
        left_length: i32,
        right: *const c_char,
        right_length: i32,
        status: *mut Status,
    ) -> i32;
}

/// `Intl.Collator`'s collators.
pub struct Collators {
    cache: Cache<Owned<UCollator>>,
    reader: Rc<Reader>,
}

impl Collators {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The collator for `tag` (its `co`, `kn` and `kf` keywords resolved) and the shim's options
    /// string `spec` (`sensitivity`: "base", "accent", "case", "variant" or ""; `punctuation`: `1`
    /// to ignore it, `0` not to, "" as the locale does), and what it resolved to: whether it
    /// ignores punctuation, whether it is numeric, its case first and its sensitivity.
    #[inline(never)]
    pub fn open(&mut self, tag: &str, spec: &str) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let at = self
            .cache
            .index(&[tag.as_bytes(), spec.as_bytes()], |out| {
                reader.with(|| open(tag, Spec(spec), out))?
            })?;
        Ok((at, self.cache.answer(at)?))
    }

    /// `Intl::CompareStrings`: `-1`, `0` or `1`.
    #[inline(never)]
    pub fn compare(&self, collator: u32, left: &str, right: &str) -> Result<i32, Error> {
        let collator = self.cache.get(collator)?;
        let (Ok(left_length), Ok(right_length)) =
            (i32::try_from(left.len()), i32::try_from(right.len()))
        else {
            return Ok(0);
        };
        self.reader.with(|| {
            let mut status = 0;
            // SAFETY: the collator is live and both strings live for the call.
            let order = unsafe {
                ucol_strcollUTF8(
                    collator.ptr(),
                    left.as_ptr().cast(),
                    left_length,
                    right.as_ptr().cast(),
                    right_length,
                    &raw mut status,
                )
            };
            if status > 0 {
                0
            } else {
                order
            }
        })
    }
}

fn collator(locale: *const c_char) -> Result<Owned<UCollator>, Error> {
    let mut status = 0;
    // SAFETY: the locale id is NUL-terminated.
    let made = unsafe { ucol_open(locale, &raw mut status) };
    Owned::new(made, status, ucol_close)
}

fn open(tag: &str, spec: Spec<'_>, out: &mut Writer<'_>) -> Result<Owned<UCollator>, Error> {
    let id = Id::tag(tag)?;
    let collator = collator(id.ptr()).or_else(|_| collator(c"".as_ptr()))?;
    let it = collator.ptr();
    let mut status = 0;
    let sensitivity = match spec.get("sensitivity") {
        "base" => Some((PRIMARY, OFF)),
        "accent" => Some((SECONDARY, OFF)),
        "case" => Some((PRIMARY, ON)),
        "variant" => Some((TERTIARY, OFF)),
        _ => None,
    };
    // SAFETY: the collator is live and this open's own.
    unsafe {
        if let Some((strength, case_level)) = sensitivity {
            ucol_setStrength(it, strength);
            ucol_setAttribute(it, CASE_LEVEL, case_level, &raw mut status);
        }
        match spec.get("punctuation") {
            "" => {}
            "1" => ucol_setAttribute(it, ALTERNATE_HANDLING, SHIFTED, &raw mut status),
            _ => ucol_setAttribute(it, ALTERNATE_HANDLING, DEFAULT, &raw mut status),
        }
    }
    check(status)?;
    // SAFETY: as above.
    let (ignores, numeric, first, case_level, strength) = unsafe {
        (
            ucol_getAttribute(it, ALTERNATE_HANDLING, &raw mut status) == SHIFTED,
            ucol_getAttribute(it, NUMERIC_COLLATION, &raw mut status) == ON,
            ucol_getAttribute(it, CASE_FIRST, &raw mut status),
            ucol_getAttribute(it, CASE_LEVEL, &raw mut status) == ON,
            ucol_getStrength(it),
        )
    };
    check(status)?;
    out.text(if ignores { b"1" } else { b"0" });
    out.text(if numeric { b"1" } else { b"0" });
    out.text(match first {
        UPPER_FIRST => b"upper",
        LOWER_FIRST => b"lower",
        _ => b"false",
    });
    out.text(match strength {
        PRIMARY if case_level => b"case",
        PRIMARY => b"base",
        SECONDARY => b"accent",
        _ => b"variant",
    });
    Ok(collator)
}
