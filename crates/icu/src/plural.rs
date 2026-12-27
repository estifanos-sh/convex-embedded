//! docs/spec/runtime/icu.yaml, Plural

use crate::ffi::{Id, Owned, Status, UChar, UEnumeration, enumerate, opaque, uenum_close};
use crate::number::{
    Ends, Ranged, Results, Skeleton, UFormattedNumber, UFormattedNumberRange, UNumberFormatter,
    Value,
};
use crate::{Bytes, Cache, Error, Icu, Spec, Writer, check};

opaque!(UPluralRules);

const CARDINAL: i32 = 0;
const ORDINAL: i32 = 1;

/// docs/spec/runtime/icu.yaml, Plural
const CATEGORIES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn uplrules_openForType(
        locale: *const std::ffi::c_char,
        kind: i32,
        status: *mut Status,
    ) -> *mut UPluralRules;
    fn uplrules_close(rules: *mut UPluralRules);
    fn uplrules_selectFormatted(
        rules: *const UPluralRules,
        number: *const UFormattedNumber,
        keyword: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uplrules_selectForRange(
        rules: *const UPluralRules,
        range: *const UFormattedNumberRange,
        keyword: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uplrules_getKeywords(rules: *const UPluralRules, status: *mut Status) -> *mut UEnumeration;
}

/// docs/spec/runtime/icu.yaml, Plural, Kept
pub(crate) struct Plural {
    rules: Owned<UPluralRules>,
    formatter: Owned<UNumberFormatter>,
    ranged: Ranged,
}

impl Plural {
    fn open(tag: &str, kind: i32, spec: Spec<'_>, out: &mut Writer<'_>) -> Result<Self, Error> {
        let id = Id::tag(tag)?;
        let base;
        let (rules, resolved) = if let Ok(rules) = Self::rules(&id, kind) {
            (rules, &id)
        } else {
            base = id.base()?;
            (Self::rules(&base, kind)?, &base)
        };
        let keywords = Owned::opened(uenum_close, |status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { uplrules_getKeywords(rules.ptr(), status) }
        })?;
        let mut found = 0u8;
        enumerate(&keywords, &mut |keyword| {
            if let Some(at) = CATEGORIES
                .iter()
                .position(|category| category.as_bytes() == keyword)
            {
                found |= 1 << at;
            }
        })?;
        for (at, category) in CATEGORIES.iter().enumerate() {
            if found & (1 << at) != 0 {
                out.text(category.as_bytes());
            }
        }
        let skeleton = Self::skeleton(spec);
        let formatter = skeleton.formatter(resolved)?;
        Ok(Self {
            rules,
            formatter,
            ranged: Ranged::new(id, skeleton),
        })
    }

    fn rules(id: &Id, kind: i32) -> Result<Owned<UPluralRules>, Error> {
        Owned::opened(uplrules_close, |status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { uplrules_openForType(id.ptr(), kind, status) }
        })
    }

    /// docs/spec/runtime/icu.yaml, Plural
    fn skeleton(spec: Spec<'_>) -> Skeleton {
        let mut skeleton = Skeleton::new();
        skeleton.digits(spec);
        skeleton.notation(spec);
        skeleton
    }
}

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) struct Plurals {
    cache: Cache<Plural>,
    results: Results,
}

impl Plurals {
    pub(crate) fn new() -> Self {
        Self {
            cache: Cache::new(),
            results: Results::new(),
        }
    }
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Plural
    #[inline(never)]
    pub fn plural_open(
        &mut self,
        locale: &str,
        ordinal: bool,
        spec: &str,
    ) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let cache = &mut self.plural.cache;
        let kind = if ordinal { ORDINAL } else { CARDINAL };
        let key = kind.to_le_bytes();
        let at = cache.index(&[locale.as_bytes(), &key[..1], spec.as_bytes()], |out| {
            reader.with(|| Plural::open(locale, kind, Spec(spec), out))?
        })?;
        Ok((at, cache.answer(at)?))
    }

    /// docs/spec/runtime/icu.yaml, Plural
    #[inline(never)]
    pub fn plural_select(&mut self, at: u32, value: f64) -> Result<Bytes, Error> {
        let Plurals { cache, results } = &mut self.plural;
        let plural = cache.get(at)?;
        self.reader.with(|| {
            let result = results.format(&plural.formatter, Value::Double(value))?;
            keyword(|out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe {
                    uplrules_selectFormatted(
                        plural.rules.ptr(),
                        result.ptr(),
                        out,
                        capacity,
                        status,
                    )
                }
            })
        })?
    }

    /// docs/spec/runtime/icu.yaml, Plural
    #[inline(never)]
    pub fn plural_range(&mut self, at: u32, start: f64, end: f64) -> Result<Bytes, Error> {
        let Plurals { cache, results } = &mut self.plural;
        let Plural { rules, ranged, .. } = cache.get(at)?;
        self.reader.with(|| {
            let result = results.range(ranged.get()?, &Ends::Doubles(start, end))?;
            keyword(|out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { uplrules_selectForRange(rules.ptr(), result.ptr(), out, capacity, status) }
            })
        })?
    }
}

/// docs/spec/runtime/icu.yaml, Plural
fn keyword(select: impl FnOnce(*mut UChar, i32, &mut Status) -> i32) -> Result<Bytes, Error> {
    let mut units = [0; 16];
    let mut status = 0;
    let length = select(units.as_mut_ptr(), 16, &mut status);
    check(status)?;
    let mut answer = Bytes::default();
    answer.writer().units(
        units
            .get(..usize::try_from(length).unwrap_or(0))
            .unwrap_or_default(),
    );
    Ok(answer)
}
