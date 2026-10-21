//! ICU4C 77.1 over the ICU data Convex's runtime hands V8 (`deno_core_icudata` 0.77.0: Chromium's
//! filter, tz 2025b), so every locale-sensitive answer is the one a Convex deployment computes.
//! It knows nothing of JavaScript: a service of [`Icu`] takes resolved options and answers plain
//! values, and the engine's natives adapt them (`crates/runtime/src/native/intl`).
//!
//! Its rules (`docs/laws/engine.md`, "Intl"):
//!
//! - ICU's data is read an item at a time from the host's [`Pack`], synchronously, at the item's
//!   first open and never before: an engine that never touches `Intl` holds none of it. The
//!   build installed every item before the device counted as ready, so a read that fails is a
//!   packaging bug, answered as [`Error::Pack`] whatever ICU would have fallen back to.
//! - "Not in the dataset" and "not installed" stay apart: an item Convex's dataset lacks is ICU's
//!   own missing resource, which it falls back from as V8's ICU does (`data.rs`).
//! - What ICU read stays resident until the last `Icu` closes and ICU is torn down, since ICU's
//!   process-wide caches keep pointers into it.
//! - A formatter is built once per (locale, options) and kept, owned by its service, until the
//!   `Icu` closes; a service answers its index.
//! - No I/O but the pack's reads, no clock, no environment: ICU's default time zone and locale are
//!   never read, every call names its own.
//!
//! Each service calls ICU4C's C API where V8 14.9's `src/objects/js-*.cc` calls its C++ API, call
//! for call. ICU replaces a locale's aliases only in C++, so [`locale`] ports that step. Natively
//! ICU4C links into this crate; in the browser it is a WebAssembly module of its own that shares the engine's
//! memory, which the host instantiates at the first call into it.
//!
//! Architecture: `docs/content/architecture/crates/icu/+page.md`.

pub mod collator;
mod data;
pub mod date;
mod formatted;
pub mod list;
pub mod locale;
pub mod names;
pub mod number;
pub mod plural;
pub mod relative;
pub mod segment;
pub mod zones;

use std::ffi::c_char;
use std::fmt;
use std::hash::Hasher as _;
use std::ptr::NonNull;
use std::rc::Rc;

pub use pack::Pack;
use rustc_hash::{FxHashMap, FxHasher};

use crate::data::Reader;

/// The digest of the data every item is read from, Convex's `icudtl.dat`, which this build pins
/// (`build.rs`): a pack's `icu` section is this file or the engine refuses it, so no pack changes
/// an `Intl` answer.
pub const DATA: pack::Digest = pack::Digest::spelled(env!("CONVEX_ICU_DATA").as_bytes());

/// ICU over one engine's pack: its services, each with the formatters it built.
pub struct Icu {
    pub locale: locale::Locales,
    pub collator: collator::Collators,
    pub date: date::Dates,
    pub list: list::Lists,
    pub names: names::Names,
    pub number: number::Numbers,
    pub plural: plural::Plurals,
    pub relative: relative::Relatives,
    pub segment: segment::Segmenters,
    pub zone: zones::Zones,
}

impl Icu {
    /// ICU reading `pack`. Nothing is read until a service needs an item.
    #[must_use]
    pub fn open(pack: Box<dyn Pack>) -> Self {
        let reader = Rc::new(Reader::open(pack));
        Self {
            locale: locale::Locales::new(Rc::clone(&reader)),
            collator: collator::Collators::new(Rc::clone(&reader)),
            date: date::Dates::new(Rc::clone(&reader)),
            list: list::Lists::new(Rc::clone(&reader)),
            names: names::Names::new(Rc::clone(&reader)),
            number: number::Numbers::new(Rc::clone(&reader)),
            plural: plural::Plurals::new(Rc::clone(&reader)),
            relative: relative::Relatives::new(Rc::clone(&reader)),
            segment: segment::Segmenters::new(Rc::clone(&reader)),
            zone: zones::Zones::new(reader),
        }
    }
}

/// Why a call into ICU answered nothing.
#[derive(Debug)]
pub enum Error {
    /// The pack failed to answer an item ICU opened.
    Pack(pack::Error),
    /// ICU's own failure, its `UErrorCode`: where V8 throws its "Icu error".
    Icu(i32),
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pack(failed) => failed.fmt(out),
            Self::Icu(code) => write!(out, "ICU failed with code {code}"),
        }
    }
}

impl std::error::Error for Error {}

/// ICU's `UErrorCode`: zero and the warnings below it succeed.
type Status = i32;

/// ICU's UTF-16 code unit.
type UChar = u16;

/// ICU's `UBool`, an `int8_t` (`umachine.h`).
type UBool = i8;

const ILLEGAL_ARGUMENT: Status = 1;
const BUFFER_OVERFLOW: Status = 15;

#[cold]
#[inline(never)]
const fn failed(status: Status) -> Error {
    Error::Icu(status)
}

/// `status` as a result.
const fn check(status: Status) -> Result<(), Error> {
    if status > 0 {
        return Err(failed(status));
    }
    Ok(())
}

/// Declares opaque ICU types, only ever behind a pointer.
macro_rules! opaque {
    ($($name:ident),* $(,)?) => {
        $(
            #[repr(C)]
            pub(crate) struct $name {
                _private: [u8; 0],
            }
        )*
    };
}
pub(crate) use opaque;

opaque!(UEnumeration);

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn uloc_forLanguageTag(
        tag: *const c_char,
        id: *mut c_char,
        capacity: i32,
        parsed: *mut i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_setKeywordValue(
        keyword: *const c_char,
        value: *const c_char,
        buffer: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_toLegacyKey(keyword: *const c_char) -> *const c_char;
    fn uloc_toLegacyType(keyword: *const c_char, value: *const c_char) -> *const c_char;
    fn uloc_getBaseName(
        id: *const c_char,
        name: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uenum_next(
        values: *mut UEnumeration,
        length: *mut i32,
        status: *mut Status,
    ) -> *const c_char;
    fn uenum_close(values: *mut UEnumeration);
}

/// An object ICU opened, closed once when this drops.
struct Owned<T> {
    ptr: NonNull<T>,
    close: unsafe extern "C" fn(*mut T),
}

impl<T> Owned<T> {
    /// What an open answered with its `status`; an object it made is closed even where the
    /// status failed it.
    fn new(
        ptr: *mut T,
        status: Status,
        close: unsafe extern "C" fn(*mut T),
    ) -> Result<Self, Error> {
        let owned = NonNull::new(ptr).map(|ptr| Self { ptr, close });
        check(status)?;
        owned.ok_or_else(|| failed(-1))
    }

    const fn ptr(&self) -> *mut T {
        self.ptr.as_ptr()
    }

    /// The object, for an owner that adopts it.
    fn release(self) -> *mut T {
        std::mem::ManuallyDrop::new(self).ptr()
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: ICU opened the object for `close`, which closes it once.
        unsafe { (self.close)(self.ptr.as_ptr()) };
    }
}

/// What `cell` holds, made by `make` the first time.
fn lazily<T>(
    cell: &std::cell::OnceCell<T>,
    make: impl FnOnce() -> Result<T, Error>,
) -> Result<&T, Error> {
    if let Some(held) = cell.get() {
        return Ok(held);
    }
    let value = make()?;
    Ok(cell.get_or_init(|| value))
}

/// The NUL-terminated strings ICU names `UEnumeration`'s items with, each handed to `each`.
fn enumerate(values: &Owned<UEnumeration>, each: &mut dyn FnMut(&[u8])) -> Result<(), Error> {
    loop {
        let mut status = 0;
        let mut length = 0;
        // SAFETY: the enumeration is live; it answers a string it owns until its next call.
        let next = unsafe { uenum_next(values.ptr(), &raw mut length, &raw mut status) };
        check(status)?;
        if next.is_null() {
            return Ok(());
        }
        // SAFETY: as above, `length` bytes at `next`.
        each(unsafe {
            std::slice::from_raw_parts(next.cast(), usize::try_from(length).unwrap_or(0))
        });
    }
}

/// Bytes held on the stack where they fit, the heap where they do not.
const INLINE: usize = 96;
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "96 fits"
)]
const INLINE_CAPACITY: i32 = INLINE as i32 - 1;

/// A NUL-terminated string for ICU, such as a locale id.
pub(crate) struct Chars {
    inline: [u8; INLINE],
    heap: Vec<u8>,
}

impl Chars {
    const fn empty() -> Self {
        Self {
            inline: [0; INLINE],
            heap: Vec::new(),
        }
    }

    /// `text` cut at its first NUL, as C reads it.
    pub(crate) fn of(text: impl AsRef<[u8]>) -> Self {
        Self::joined(&[text.as_ref()], b'_')
    }

    /// `text` lower-cased (ASCII), cut at its first NUL.
    pub(crate) fn lowered(text: &str) -> Self {
        let mut out = Self::of(text);
        out.map(|byte| byte.to_ascii_lowercase());
        out
    }

    /// Each byte as `each` maps it.
    pub(crate) fn map(&mut self, each: impl Fn(u8) -> u8) {
        let held = if self.heap.is_empty() {
            &mut self.inline[..]
        } else {
            &mut self.heap[..]
        };
        for byte in held.iter_mut().take_while(|byte| **byte != 0) {
            *byte = each(*byte);
        }
    }

    /// The first part, then each nonempty part after it behind `separator`, each cut at its
    /// first NUL.
    pub(crate) fn joined(parts: &[&[u8]], separator: u8) -> Self {
        fn cut<'a>(part: &&'a [u8]) -> &'a [u8] {
            part.split(|&byte| byte == 0).next().unwrap_or_default()
        }
        let length: usize = parts
            .iter()
            .map(cut)
            .enumerate()
            .map(|(at, part)| match (at, part.len()) {
                (0, length) => length,
                (_, 0) => 0,
                (_, length) => length + 1,
            })
            .sum();
        let mut out = Self::empty();
        if length >= INLINE {
            out.heap.reserve_exact(length + 1);
        }
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            if length < INLINE {
                if let Some(slot) = out.inline.get_mut(at..at + bytes.len()) {
                    slot.copy_from_slice(bytes);
                }
            } else {
                out.heap.extend_from_slice(bytes);
            }
            at += bytes.len();
        };
        for (index, part) in parts.iter().map(cut).enumerate() {
            if index > 0 {
                if part.is_empty() {
                    continue;
                }
                put(&[separator]);
            }
            put(part);
        }
        if length >= INLINE {
            out.heap.push(0);
        }
        out
    }

    /// The string `write` answers, given a buffer and its capacity, asked again with room enough
    /// where it overflowed.
    fn written(write: &mut dyn FnMut(*mut c_char, i32, &mut Status) -> i32) -> Result<Self, Error> {
        let mut out = Self::empty();
        let mut status = 0;
        let length = write(out.inline.as_mut_ptr().cast(), INLINE_CAPACITY, &mut status);
        let length = usize::try_from(length).map_err(|_| failed(-1))?;
        if status != BUFFER_OVERFLOW && length < INLINE {
            check(status)?;
            if let Some(end) = out.inline.get_mut(length) {
                *end = 0;
            }
            return Ok(out);
        }
        out.heap = vec![0; length + 1];
        let capacity = i32::try_from(length + 1).map_err(|_| failed(-1))?;
        let mut status = 0;
        write(out.heap.as_mut_ptr().cast(), capacity, &mut status);
        check(status)?;
        Ok(out)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        let all = if self.heap.is_empty() {
            &self.inline[..]
        } else {
            &self.heap[..]
        };
        let end = all.iter().position(|&byte| byte == 0).unwrap_or(all.len());
        all.get(..end).unwrap_or_default()
    }

    pub(crate) fn ptr(&self) -> *const c_char {
        if self.heap.is_empty() {
            self.inline.as_ptr().cast()
        } else {
            self.heap.as_ptr().cast()
        }
    }

    /// This locale id with the keyword `key` set to `value`, or removed where `value` is null or
    /// empty (`uloc_setKeywordValue`).
    pub(crate) fn keyword(&self, key: *const c_char, value: *const c_char) -> Result<Self, Error> {
        let id = self.bytes();
        Self::written(&mut |out, capacity, status| {
            if usize::try_from(capacity).map_or(true, |room| room <= id.len()) {
                *status = BUFFER_OVERFLOW;
                return i32::try_from(id.len() + INLINE).unwrap_or(i32::MAX);
            }
            // SAFETY: `out` holds at least `capacity` bytes, more than the id, so room for it and
            // its NUL; the key and value are NUL-terminated or a null value.
            unsafe {
                std::ptr::copy_nonoverlapping(id.as_ptr(), out.cast::<u8>(), id.len());
                *out.add(id.len()) = 0;
                uloc_setKeywordValue(key, value, out, capacity, status)
            }
        })
    }
}

/// An ICU locale id.
pub(crate) struct Id(Chars);

impl Id {
    /// `Locale::forLanguageTag`: the id of the whole of `tag`, or ICU's refusal.
    pub(crate) fn tag(tag: &str) -> Result<Self, Error> {
        Self::read(&Chars::of(tag))
    }

    /// `Locale::forLanguageTag` of a tag already held for ICU.
    pub(crate) fn read(text: &Chars) -> Result<Self, Error> {
        let mut parsed = 0;
        let id = Chars::written(&mut |out, capacity, status| {
            // SAFETY: `text` is NUL-terminated and `out` holds `capacity` bytes and one more.
            unsafe { uloc_forLanguageTag(text.ptr(), out, capacity, &raw mut parsed, status) }
        })?;
        if usize::try_from(parsed).ok() != Some(text.bytes().len()) {
            return Err(failed(ILLEGAL_ARGUMENT));
        }
        Ok(Self(id))
    }

    /// `Locale::setUnicodeKeywordValue`: this id with the Unicode extension `key` set to `value`.
    pub(crate) fn keyword(&self, key: &std::ffi::CStr, value: &str) -> Result<Self, Error> {
        let value = Chars::of(value);
        // SAFETY: both are NUL-terminated; ICU answers static strings or null.
        let (key, value) = unsafe {
            (
                uloc_toLegacyKey(key.as_ptr()),
                uloc_toLegacyType(key.as_ptr(), value.ptr()),
            )
        };
        if key.is_null() || value.is_null() {
            return Err(failed(ILLEGAL_ARGUMENT));
        }
        self.0.keyword(key, value).map(Self)
    }

    /// This id without the Unicode extension `key` (`Locale::setUnicodeKeywordValue(key, nullptr)`).
    pub(crate) fn without(&self, key: &std::ffi::CStr) -> Result<Self, Error> {
        // SAFETY: the key is NUL-terminated; ICU answers a static string or null.
        let key = unsafe { uloc_toLegacyKey(key.as_ptr()) };
        if key.is_null() {
            return Err(failed(ILLEGAL_ARGUMENT));
        }
        self.0.keyword(key, std::ptr::null()).map(Self)
    }

    /// The id's language, script and region, without its keywords (`Locale::getBaseName`).
    pub(crate) fn base(&self) -> Result<Self, Error> {
        Chars::written(&mut |out, capacity, status| {
            // SAFETY: the id is NUL-terminated and `out` holds `capacity` bytes and one more.
            unsafe { uloc_getBaseName(self.ptr(), out, capacity, status) }
        })
        .map(Self)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }

    pub(crate) fn ptr(&self) -> *const c_char {
        self.0.ptr()
    }
}

/// The options string the shim hands an open (`intl/*.ts`): `key=value` pairs joined by `;`, a
/// key it lacks read as "".
#[derive(Clone, Copy)]
struct Spec<'a>(&'a str);

impl<'a> Spec<'a> {
    fn get(self, key: &str) -> &'a str {
        self.0
            .split(';')
            .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_default()
    }

    /// The key's integer, or 0.
    fn number(self, key: &str) -> i32 {
        self.get(key).parse().unwrap_or(0)
    }
}

/// What a call answers: strings, each a little-endian `u32` length and its UTF-8.
#[derive(Default)]
pub struct Bytes(Vec<u8>);

impl Bytes {
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn strings(&self) -> Strings<'_> {
        Strings(&self.0)
    }

    fn writer(&mut self) -> Writer<'_> {
        Writer(&mut self.0)
    }
}

/// Writes an answer's strings.
struct Writer<'a>(&'a mut Vec<u8>);

impl Writer<'_> {
    fn text(&mut self, text: &[u8]) {
        self.0.reserve(4 + text.len());
        let length = u32::try_from(text.len()).unwrap_or(u32::MAX);
        self.0.extend_from_slice(&length.to_le_bytes());
        self.0.extend_from_slice(text);
    }

    /// UTF-16 as UTF-8, `map` applied to each code unit and an unpaired surrogate written as
    /// U+FFFD, as ICU's `toUTF8` writes it.
    fn units_with(&mut self, units: &[UChar], map: impl Fn(UChar) -> UChar) {
        let decoded = || char::decode_utf16(units.iter().map(|&unit| map(unit)));
        let length: usize = decoded().map(|unit| unit.map_or(3, char::len_utf8)).sum();
        self.0.reserve(4 + length);
        self.0
            .extend_from_slice(&u32::try_from(length).unwrap_or(u32::MAX).to_le_bytes());
        let mut buffer = [0u8; 4];
        for unit in decoded() {
            let unit = unit.unwrap_or(char::REPLACEMENT_CHARACTER);
            self.0
                .extend_from_slice(unit.encode_utf8(&mut buffer).as_bytes());
        }
    }

    fn units(&mut self, units: &[UChar]) {
        self.units_with(units, |unit| unit);
    }

    fn number(&mut self, value: i64) {
        let mut digits = [0u8; 20];
        let mut at = digits.len();
        let mut rest = value.unsigned_abs();
        loop {
            at -= 1;
            if let (Some(slot), Ok(digit)) = (digits.get_mut(at), u8::try_from(rest % 10)) {
                *slot = b'0' + digit;
            }
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        if value < 0 {
            at -= 1;
            if let Some(slot) = digits.get_mut(at) {
                *slot = b'-';
            }
        }
        self.text(digits.get(at..).unwrap_or_default());
    }
}

/// The strings of an answer's bytes, in order.
pub struct Strings<'a>(pub &'a [u8]);

impl<'a> Iterator for Strings<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let (length, rest) = self.0.split_first_chunk::<4>()?;
        let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
        let (text, rest) = rest.split_at_checked(length)?;
        self.0 = rest;
        Some(std::str::from_utf8(text).unwrap_or_default())
    }
}

/// Items of one kind, each built once for its key and found again by its index; the answer each
/// open gave is kept beside it.
///
/// A key is a list of strings. Each entry holds its key and its answer in one allocation of
/// exactly their size, so an open keeps no slack of amortized growth, and a lookup that hits
/// allocates nothing at all.
struct Cache<T> {
    slots: FxHashMap<u64, u32>,
    entries: Vec<Entry<T>>,
    /// Where a build writes its answer before it is kept: reused, so it grows once.
    scratch: Vec<u8>,
}

struct Entry<T> {
    item: T,
    /// The key's parts, each ended by `END`, then the answer.
    bytes: Box<[u8]>,
    key: u32,
    /// The entry before it with the same hash, or `u32::MAX`.
    prior: u32,
}

impl<T> Entry<T> {
    fn key(&self) -> &[u8] {
        self.bytes.get(..self.key as usize).unwrap_or_default()
    }

    fn answer(&self) -> &[u8] {
        self.bytes.get(self.key as usize..).unwrap_or_default()
    }
}

/// No key part holds this byte, which no UTF-8 holds.
const END: u8 = 0xff;

impl<T> Cache<T> {
    fn new() -> Self {
        Self {
            slots: FxHashMap::default(),
            entries: Vec::new(),
            scratch: Vec::new(),
        }
    }

    fn hash(parts: &[&[u8]]) -> u64 {
        let mut hasher = FxHasher::default();
        for part in parts {
            hasher.write(part);
            hasher.write_u8(END);
        }
        hasher.finish()
    }

    fn matches(entry: &Entry<T>, parts: &[&[u8]]) -> bool {
        let mut key = entry.key();
        for part in parts {
            let Some(rest) = key
                .strip_prefix(*part)
                .and_then(|rest| rest.strip_prefix(&[END]))
            else {
                return false;
            };
            key = rest;
        }
        key.is_empty()
    }

    /// The index of the item for `parts`, built by `build` (which writes its answer) the first
    /// time.
    fn index(
        &mut self,
        parts: &[&[u8]],
        build: impl FnOnce(&mut Writer<'_>) -> Result<T, Error>,
    ) -> Result<u32, Error> {
        let hash = Self::hash(parts);
        let mut at = self.slots.get(&hash).copied().unwrap_or(u32::MAX);
        while let Some(entry) = self.entries.get(at as usize) {
            if Self::matches(entry, parts) {
                return Ok(at);
            }
            at = entry.prior;
        }
        self.scratch.clear();
        let item = build(&mut Writer(&mut self.scratch))?;
        let key: usize = parts.iter().map(|part| part.len() + 1).sum();
        let mut bytes = Vec::with_capacity(key + self.scratch.len());
        for part in parts {
            bytes.extend_from_slice(part);
            bytes.push(END);
        }
        bytes.extend_from_slice(&self.scratch);
        let index = u32::try_from(self.entries.len()).map_err(|_| failed(-1))?;
        let entry = Entry {
            item,
            bytes: bytes.into_boxed_slice(),
            key: u32::try_from(key).map_err(|_| failed(-1))?,
            prior: self.slots.get(&hash).copied().unwrap_or(u32::MAX),
        };
        self.entries.push(entry);
        self.slots.insert(hash, index);
        Ok(index)
    }

    fn entry(&self, at: u32) -> Result<&Entry<T>, Error> {
        self.entries.get(at as usize).ok_or_else(|| failed(-1))
    }

    fn get(&self, at: u32) -> Result<&T, Error> {
        self.entry(at).map(|entry| &entry.item)
    }

    fn answer(&self, at: u32) -> Result<&[u8], Error> {
        self.entry(at).map(Entry::answer)
    }

    /// The parts of the item's key.
    fn key(&self, at: u32) -> Result<impl Iterator<Item = &str>, Error> {
        let key = self.entry(at)?.key();
        let key = key.strip_suffix(&[END]).unwrap_or(key);
        Ok(key
            .split(|&byte| byte == END)
            .map(|part| std::str::from_utf8(part).unwrap_or_default()))
    }
}

/// The one result object a service formats every value into, opened at its first use: each call
/// reads it before the next formats into it again.
struct Slot<T> {
    held: std::cell::RefCell<Option<Owned<T>>>,
    open: unsafe extern "C" fn(*mut Status) -> *mut T,
    close: unsafe extern "C" fn(*mut T),
}

impl<T> Slot<T> {
    const fn new(
        open: unsafe extern "C" fn(*mut Status) -> *mut T,
        close: unsafe extern "C" fn(*mut T),
    ) -> Self {
        Self {
            held: std::cell::RefCell::new(None),
            open,
            close,
        }
    }

    /// `use` of the result, which it formats into and reads.
    fn with<R>(&self, using: impl FnOnce(&Owned<T>) -> Result<R, Error>) -> Result<R, Error> {
        let mut held = self.held.try_borrow_mut().map_err(|_| failed(-1))?;
        let result = match &mut *held {
            Some(result) => result,
            empty => {
                let mut status = 0;
                // SAFETY: the open answers a new result or a failed status.
                let made = unsafe { (self.open)(&raw mut status) };
                empty.insert(Owned::new(made, status, self.close)?)
            }
        };
        using(result)
    }
}

/// A UTF-16 string ICU writes, held on the stack where it fits.
pub(crate) struct Units {
    inline: [UChar; INLINE],
    heap: Vec<UChar>,
    length: usize,
}

impl Units {
    /// The string `write` answers, given a buffer and its capacity, asked again with room enough
    /// where it overflowed.
    fn written(write: &mut dyn FnMut(*mut UChar, i32, &mut Status) -> i32) -> Result<Self, Error> {
        let mut out = Self {
            inline: [0; INLINE],
            heap: Vec::new(),
            length: 0,
        };
        let mut status = 0;
        let length = write(out.inline.as_mut_ptr(), INLINE_CAPACITY, &mut status);
        let length = usize::try_from(length).map_err(|_| failed(-1))?;
        if status != BUFFER_OVERFLOW {
            check(status)?;
            out.length = length.min(INLINE);
            return Ok(out);
        }
        out.heap = vec![0; length + 1];
        let capacity = i32::try_from(length + 1).map_err(|_| failed(-1))?;
        let mut status = 0;
        let length = write(out.heap.as_mut_ptr(), capacity, &mut status);
        check(status)?;
        out.length = usize::try_from(length)
            .map_err(|_| failed(-1))?
            .min(out.heap.len());
        Ok(out)
    }

    fn units(&self) -> &[UChar] {
        let all = if self.heap.is_empty() {
            &self.inline[..]
        } else {
            &self.heap[..]
        };
        all.get(..self.length).unwrap_or_default()
    }
}
