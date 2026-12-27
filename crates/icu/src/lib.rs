//! docs/spec/runtime/icu.yaml, Pinned, Loaded, Called

mod alias;
pub mod collator;
mod data;
pub mod date;
mod ffi;
mod formatted;
pub mod list;
pub mod locale;
pub mod names;
pub mod number;
pub mod plural;
pub mod relative;
pub mod segment;
pub mod zones;

use std::fmt;

pub use pack::Pack;
use rustc_hash::FxHashMap;

use crate::data::Reader;
use crate::ffi::{Status, UChar};

/// docs/spec/runtime/icu.yaml, Pinned
pub const DATA: pack::Digest = pack::Digest::spelled(env!("CONVEX_ICU_DATA").as_bytes());

/// docs/spec/runtime/icu.yaml, Owned, Kept
pub struct Icu {
    locale: locale::Locales,
    collator: Cache<collator::Collator>,
    date: date::Dates,
    list: list::Lists,
    names: Cache<names::Table>,
    number: number::Numbers,
    plural: plural::Plurals,
    relative: relative::Relatives,
    segment: Cache<segment::Segmenter>,
    zone: zones::Zone,
    fields: formatted::Fields,
    reader: Reader,
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Loaded
    #[must_use]
    pub fn open(pack: Box<dyn Pack>) -> Self {
        Self {
            locale: locale::Locales::new(),
            collator: Cache::new(),
            date: date::Dates::new(),
            list: list::Lists::new(),
            names: Cache::new(),
            number: number::Numbers::new(),
            plural: plural::Plurals::new(),
            relative: relative::Relatives::new(),
            segment: Cache::new(),
            zone: ffi::Lazy::Unmade(()),
            fields: formatted::Fields::new(),
            reader: Reader::open(pack),
        }
    }
}

/// docs/spec/runtime/icu.yaml, Called
#[derive(Debug)]
pub enum Error {
    /// docs/spec/runtime/icu.yaml, Loaded
    Pack(pack::Error),
    /// docs/spec/runtime/icu.yaml, Called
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

/// docs/spec/runtime/icu.yaml, Called
#[cold]
#[optimize(size)]
#[inline(never)]
const fn failed(status: Status) -> Error {
    Error::Icu(status)
}

/// docs/spec/runtime/icu.yaml, Called
const fn check(status: Status) -> Result<(), Error> {
    if status > 0 {
        return Err(failed(status));
    }
    Ok(())
}

/// docs/spec/runtime/icu.yaml, Answered
#[derive(Clone, Copy)]
struct Spec<'a>(&'a str);

impl<'a> Spec<'a> {
    fn get(self, key: &str) -> &'a str {
        self.0
            .split(';')
            .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_default()
    }

    /// docs/spec/runtime/icu.yaml, Answered
    fn number(self, key: &str) -> i32 {
        self.get(key).parse().unwrap_or(0)
    }
}

/// docs/spec/runtime/icu.yaml, Answered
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

/// docs/spec/runtime/icu.yaml, Answered
struct Writer<'a>(&'a mut Vec<u8>);

impl Writer<'_> {
    fn text(&mut self, text: &[u8]) {
        self.0.reserve(4 + text.len());
        let length = u32::try_from(text.len()).unwrap_or(u32::MAX);
        self.0.extend_from_slice(&length.to_le_bytes());
        self.0.extend_from_slice(text);
    }

    /// docs/spec/runtime/icu.yaml, Answered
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
}

/// docs/spec/runtime/icu.yaml, Answered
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

/// docs/spec/runtime/icu.yaml, Kept
const END: u8 = 0xff;

/// docs/spec/runtime/icu.yaml, Kept
struct Cache<T> {
    at: FxHashMap<Vec<u8>, u32>,
    entries: Vec<(T, Box<[u8]>)>,
    key: Vec<u8>,
}

impl<T> Cache<T> {
    fn new() -> Self {
        Self {
            at: FxHashMap::default(),
            entries: Vec::new(),
            key: Vec::new(),
        }
    }

    /// docs/spec/runtime/icu.yaml, Kept
    fn index(
        &mut self,
        parts: &[&[u8]],
        build: impl FnOnce(&mut Writer<'_>) -> Result<T, Error>,
    ) -> Result<u32, Error> {
        self.key.clear();
        for part in parts {
            self.key.extend_from_slice(part);
            self.key.push(END);
        }
        if let Some(&at) = self.at.get(&self.key) {
            return Ok(at);
        }
        let mut answer = Vec::new();
        let item = build(&mut Writer(&mut answer))?;
        let at = u32::try_from(self.entries.len()).map_err(|_| failed(-1))?;
        self.entries.push((item, answer.into_boxed_slice()));
        self.at.insert(self.key.clone(), at);
        Ok(at)
    }

    fn get(&mut self, at: u32) -> Result<&mut T, Error> {
        self.entries
            .get_mut(at as usize)
            .map(|(item, _)| item)
            .ok_or_else(|| failed(-1))
    }

    fn answer(&self, at: u32) -> Result<&[u8], Error> {
        self.entries
            .get(at as usize)
            .map(|(_, answer)| &**answer)
            .ok_or_else(|| failed(-1))
    }
}
