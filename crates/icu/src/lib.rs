//! ICU4C 77.1 over the ICU data Convex's runtime hands V8 (`deno_core_icudata` 0.77.0: Chromium's
//! filter, tz 2025b), so every locale-sensitive answer is the one a Convex deployment computes.
//! It knows nothing of JavaScript: a service of [`Icu`] takes resolved options and answers plain
//! values, and the engine's natives adapt them (`crates/script/src/native/intl`).
//!
//! Its rules (`docs/laws/engine.md`, "Intl"):
//!
//! - ICU's data is read an item at a time from the host's [`Pack`], synchronously, at the item's
//!   first open and never before: an engine that never touches `Intl` holds none of it. The
//!   build installed every item before the device counted as ready, so a read that fails is a
//!   packaging bug, answered as [`Error::Pack`] whatever ICU would have fallen back to.
//! - "Not in the dataset" and "not installed" stay apart: an item Convex's dataset lacks is ICU's
//!   own missing resource, which it falls back from as V8's ICU does (`glue/data.cpp`).
//! - What ICU read stays resident until the last `Icu` closes and ICU is torn down, since ICU's
//!   process-wide caches keep pointers into it.
//! - A formatter is built once per (locale, options) and kept, owned by its service, until the
//!   `Icu` closes; a service answers its index.
//! - No I/O but the pack's reads, no clock, no environment: ICU's default time zone and locale are
//!   never read, every call names its own.
//!
//! The glue (`glue/*.cpp`) mirrors V8 14.9's `src/objects/js-*.cc` call for call. Natively it links
//! into this crate; in the browser it is a WebAssembly module of its own, sharing the engine's
//! memory and function table, which the host instantiates at the first call into it.

pub mod collator;
mod data;
pub mod date;
pub mod list;
pub mod locale;
pub mod names;
pub mod number;
pub mod plural;
pub mod relative;
pub mod segment;
pub mod zones;

use std::ffi::{c_char, c_void};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ptr::NonNull;
use std::rc::Rc;

pub use pack::Pack;
use rustc_hash::FxHashMap;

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

#[cold]
#[inline(never)]
const fn failed(status: Status) -> Error {
    Error::Icu(status)
}

/// What the glue answers: strings, each a little-endian `u32` length and its UTF-8, in a buffer
/// the glue allocated and this frees.
#[repr(C)]
pub struct Bytes {
    ptr: *mut c_char,
    len: usize,
}

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_free(ptr: *mut c_char);
}

impl Bytes {
    const fn new() -> Self {
        Self {
            ptr: std::ptr::null_mut(),
            len: 0,
        }
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: the glue answered `len` bytes at `ptr`, which it allocated for this answer and
        // which live until this drops.
        unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
    }

    #[must_use]
    pub fn strings(&self) -> Strings<'_> {
        Strings(self.bytes())
    }
}

impl Drop for Bytes {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: the glue allocated `ptr` for this answer, freed once.
            unsafe { icu_free(self.ptr) };
        }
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

/// A call into the glue: `call` with this service's pack answering ICU's reads, its status
/// checked and its answer handed over.
fn call(reader: &Reader, call: impl FnOnce(&mut Bytes) -> Status) -> Result<Bytes, Error> {
    let mut answer = Bytes::new();
    let status = reader.with(|| call(&mut answer))?;
    if status > 0 {
        return Err(failed(status));
    }
    Ok(answer)
}

/// A C++ object the glue made, deleted by its `close` when this drops.
struct Object {
    ptr: NonNull<c_void>,
    close: unsafe extern "C" fn(*mut c_void),
}

impl Object {
    fn new(ptr: *mut c_void, close: unsafe extern "C" fn(*mut c_void)) -> Result<Self, Error> {
        NonNull::new(ptr)
            .map(|ptr| Self { ptr, close })
            .ok_or_else(|| failed(-1))
    }

    const fn ptr(&self) -> *mut c_void {
        self.ptr.as_ptr()
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: the glue made the object for `close`, which deletes it once.
        unsafe { (self.close)(self.ptr.as_ptr()) };
    }
}

/// A formatter the glue made, and what its open answered.
struct Made {
    object: Object,
    answer: Bytes,
}

impl Made {
    /// The formatter `open` makes, its handle written to the pointer it is handed, and deleted
    /// by `close`.
    fn open(
        reader: &Reader,
        close: unsafe extern "C" fn(*mut c_void),
        open: impl FnOnce(*mut *mut c_void, &mut Bytes) -> Status,
    ) -> Result<Self, Error> {
        let mut handle = std::ptr::null_mut();
        let answer = call(reader, |answer| open(&raw mut handle, answer))?;
        Ok(Self {
            object: Object::new(handle, close)?,
            answer,
        })
    }
}

/// Formatters of one kind, each built once for its key and found again by its index.
///
/// A key is the bytes its `Hash` feeds a writer, which are the same bytes for the same key: every
/// key here is strings (each ended by a byte no UTF-8 holds), integers and `Copy` options, so
/// unequal keys never feed equal bytes. A lookup writes them into a buffer the cache reuses, so a
/// hit allocates nothing and a miss keeps one copy of them.
struct Cache<T> {
    keys: FxHashMap<Box<[u8]>, u32>,
    key: Key,
    items: Vec<T>,
}

#[derive(Default)]
struct Key(Vec<u8>);

impl Hasher for Key {
    fn write(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn finish(&self) -> u64 {
        0
    }
}

impl<T> Cache<T> {
    fn new() -> Self {
        Self {
            keys: FxHashMap::default(),
            key: Key::default(),
            items: Vec::new(),
        }
    }

    fn index(
        &mut self,
        key: &(impl Hash + ?Sized),
        build: impl FnOnce() -> Result<T, Error>,
    ) -> Result<u32, Error> {
        self.key.0.clear();
        key.hash(&mut self.key);
        if let Some(&at) = self.keys.get(self.key.0.as_slice()) {
            return Ok(at);
        }
        let item = build()?;
        let at = u32::try_from(self.items.len()).map_err(|_| failed(-1))?;
        self.items.push(item);
        self.keys.insert(self.key.0.as_slice().into(), at);
        Ok(at)
    }

    fn get(&self, at: u32) -> Result<&T, Error> {
        usize::try_from(at)
            .ok()
            .and_then(|at| self.items.get(at))
            .ok_or_else(|| failed(-1))
    }
}

/// A NUL-terminated copy of `text` for the glue (a NUL inside cuts it short, as C reads it).
fn c(text: &str) -> Vec<u8> {
    let end = text.find('\0').unwrap_or(text.len());
    let mut out = Vec::with_capacity(end + 1);
    out.extend_from_slice(text.as_bytes().get(..end).unwrap_or_default());
    out.push(0);
    out
}
