//! docs/spec/runtime/icu.yaml, Locales

use std::ffi::CStr;

use crate::ffi::{Bundle, Chars, ILLEGAL_ARGUMENT, Owned, Status, enumerate, uenum_close};
use crate::locale::{
    Canonical, LocaleId, built, canonical_name, language_tag, length, typed, uloc_addLikelySubtags,
    uloc_getKeywordValue, uloc_getName, uloc_openKeywords, ulocbld_setLanguage,
    ulocbld_setLanguageTag, ulocbld_setScript,
};
use crate::{Error, failed};

/// docs/spec/runtime/icu.yaml, Locales
const MISSING_RESOURCE: Status = 2;

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) struct Aliases {
    language: Bundle,
    script: Bundle,
    territory: Bundle,
    variant: Bundle,
    subdivision: Bundle,
}

/// docs/spec/runtime/icu.yaml, Locales
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Subtags {
    language: Vec<u8>,
    script: Vec<u8>,
    region: Vec<u8>,
    variants: Vec<Vec<u8>>,
}

impl Subtags {
    fn of(id: &LocaleId<'_>) -> Self {
        let mut variants: Vec<Vec<u8>> = id
            .variant
            .to_ascii_lowercase()
            .split(|&byte| byte == b'_')
            .filter(|variant| !variant.is_empty())
            .map(<[u8]>::to_vec)
            .collect();
        variants.sort_unstable();
        variants.dedup();
        Self {
            language: id.language.to_vec(),
            script: id.script.to_vec(),
            region: id.region.to_vec(),
            variants,
        }
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn id(&self) -> Vec<u8> {
        let fields = [&self.language[..], &self.script, &self.region];
        let mut out = Chars::joined(&fields, b'_').bytes().to_vec();
        if !self.variants.is_empty() && self.script.is_empty() && self.region.is_empty() {
            out.push(b'_');
        }
        let mut variants = self.variants.clone();
        variants.sort_unstable();
        for variant in variants {
            out.push(b'_');
            out.extend(variant.to_ascii_uppercase());
        }
        out
    }
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) struct Replacement<'a> {
    language: &'a [u8],
    script: Option<&'a [u8]>,
    region: Option<&'a [u8]>,
    variant: Option<&'a [u8]>,
    extended: bool,
}

impl<'a> Replacement<'a> {
    /// docs/spec/runtime/icu.yaml, Locales
    fn decode(text: &'a [u8]) -> Self {
        let mut pieces = text.splitn(3, |&byte| byte == b'_');
        let mut out = Self {
            language: pieces.next().unwrap_or_default(),
            script: None,
            region: None,
            variant: None,
            extended: false,
        };
        let Some(piece) = pieces.next() else {
            return out;
        };
        out.extended = pieces.next().is_some();
        match piece.len() {
            4 if piece.first().is_some_and(u8::is_ascii_alphabetic) => out.script = Some(piece),
            2..=3 => out.region = Some(piece),
            4.. => out.variant = Some(piece),
            _ => out.extended = true,
        }
        out
    }
}

/// docs/spec/runtime/icu.yaml, Locales
#[derive(Clone, Copy)]
pub(crate) struct Pass {
    language: bool,
    region: bool,
    variants: bool,
}

/// docs/spec/runtime/icu.yaml, Locales
const LANGUAGE_PASSES: [Pass; 5] = [
    Pass {
        language: true,
        region: true,
        variants: true,
    },
    Pass {
        language: true,
        region: true,
        variants: false,
    },
    Pass {
        language: true,
        region: false,
        variants: true,
    },
    Pass {
        language: true,
        region: false,
        variants: false,
    },
    Pass {
        language: false,
        region: false,
        variants: true,
    },
];

impl Aliases {
    pub(crate) fn open() -> Result<Self, Error> {
        let alias = Bundle::direct(c"metadata")?.child(c"alias")?;
        Ok(Self {
            language: alias.child(c"language")?,
            script: alias.child(c"script")?,
            territory: alias.child(c"territory")?,
            variant: alias.child(c"variant")?,
            subdivision: alias.child(c"subdivision")?,
        })
    }

    /// docs/spec/runtime/icu.yaml, Locales
    pub(crate) fn replaced(&self, name: Chars) -> Result<Chars, Error> {
        let decoded = LocaleId::decode(name.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
        let Some(replaced) = self.replace(name.bytes(), &decoded)? else {
            return Ok(name);
        };
        let named = Chars::written(&mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { uloc_getName(replaced.ptr(), out, capacity, status) }
        })?;
        LocaleId::decode(named.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
        Ok(named)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn replace(&self, id: &[u8], decoded: &LocaleId<'_>) -> Result<Option<Chars>, Error> {
        let mut tags = Subtags::of(decoded);
        let mut changed = false;
        while self.step(&mut tags)? {
            changed = true;
        }
        if !changed && tags.variants.len() <= 1 && decoded.keywords.is_none() {
            return Ok(None);
        }
        let edited = self.keyworded(&Chars::of(id))?;
        let mut out = tags.id();
        let source = edited.as_ref().map_or(id, Chars::bytes);
        if let Some(at) = source.iter().position(|&byte| byte == b'@') {
            out.extend_from_slice(source.get(at..).unwrap_or_default());
        }
        Ok((out != id).then(|| Chars::of(out)))
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn find(table: &Bundle, key: &Chars) -> Result<Option<Vec<u8>>, Error> {
        match table.child(key.c_str()) {
            Err(Error::Icu(MISSING_RESOURCE)) => Ok(None),
            found => Ok(Some(
                found?
                    .string(c"replacement")?
                    .iter()
                    // docs/spec/runtime/icu.yaml, Locales
                    .map(|&unit| u8::try_from(unit).unwrap_or(0))
                    .collect(),
            )),
        }
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn step(&self, tags: &mut Subtags) -> Result<bool, Error> {
        for pass in LANGUAGE_PASSES {
            if self.language(tags, pass)? {
                return Ok(true);
            }
        }
        Ok(self.territory(tags)? || self.script(tags)? || self.variant(tags)?)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn language(&self, tags: &mut Subtags, pass: Pass) -> Result<bool, Error> {
        if (pass.region && tags.region.is_empty()) || (pass.variants && tags.variants.is_empty()) {
            return Ok(false);
        }
        let count = if pass.variants {
            tags.variants.len()
        } else {
            1
        };
        for index in 0..count {
            let variant = tags
                .variants
                .get(index)
                .filter(|variant| pass.variants && variant.len() >= 4);
            let key = Chars::joined(
                &[
                    if pass.language {
                        &tags.language
                    } else {
                        b"und"
                    },
                    if pass.region { &tags.region } else { b"" },
                    variant.map_or_default(Vec::as_slice),
                ],
                b'_',
            );
            let Some(found) = Self::find(&self.language, &key)? else {
                continue;
            };
            let parsed = Replacement::decode(&found);
            let mut next = tags.clone();
            if parsed.language != b"und" {
                next.language = parsed.language.to_vec();
            }
            if next.script.is_empty() {
                next.script = parsed.script.unwrap_or_default().to_vec();
            }
            match parsed.region {
                Some(region) if next.region.is_empty() => next.region = region.to_vec(),
                None if pass.region => next.region.clear(),
                _ => {}
            }
            let variant = variant.is_some();
            if variant && parsed.variant.is_none() {
                next.variants.remove(index);
            }
            if next == *tags && variant == parsed.variant.is_some() && !parsed.extended {
                continue;
            }
            *tags = next;
            return Ok(true);
        }
        Ok(false)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn territory(&self, tags: &mut Subtags) -> Result<bool, Error> {
        if tags.region.is_empty() {
            return Ok(false);
        }
        let Some(mut found) = Self::find(&self.territory, &Chars::of(&tags.region))? else {
            return Ok(false);
        };
        if let Some(space) = found.iter().position(|&byte| byte == b' ') {
            let language: &[u8] = if tags.language.is_empty() {
                b"und"
            } else {
                &tags.language
            };
            let script = &tags.script;
            let built = built(|builder| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe {
                    ulocbld_setLanguage(builder, language.as_ptr().cast(), length(language));
                    ulocbld_setScript(builder, script.as_ptr().cast(), length(script));
                }
            })?;
            let likely = Chars::written(&mut |out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { uloc_addLikelySubtags(built.ptr(), out, capacity, status) }
            })?;
            let country = LocaleId::decode(likely.bytes()).map_or(&[][..], |fields| fields.region);
            if !country.is_empty() && found.windows(country.len()).any(|held| held == country) {
                found = country.to_vec();
            } else {
                found.truncate(space);
            }
        }
        tags.region = found;
        Ok(true)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn script(&self, tags: &mut Subtags) -> Result<bool, Error> {
        if tags.script.is_empty() {
            return Ok(false);
        }
        let Some(found) = Self::find(&self.script, &Chars::of(&tags.script))? else {
            return Ok(false);
        };
        tags.script = found;
        Ok(true)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn variant(&self, tags: &mut Subtags) -> Result<bool, Error> {
        for index in 0..tags.variants.len() {
            let Some(variant) = tags.variants.get_mut(index) else {
                continue;
            };
            let Some(found) = Self::find(&self.variant, &Chars::of(&*variant))? else {
                continue;
            };
            if found == *variant {
                continue;
            }
            let replaced = std::mem::replace(variant, found);
            if replaced == b"heploc" {
                tags.variants.retain(|held| held != b"hepburn");
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn keyworded(&self, id: &Chars) -> Result<Option<Chars>, Error> {
        const KEYS: [&CStr; 3] = [c"rg", c"sd", c"t"];
        let keys = Owned::found(uenum_close, |status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { uloc_openKeywords(id.ptr(), status) }
        })?;
        let Some(keys) = keys else {
            return Ok(None);
        };
        let mut present = [false; 3];
        enumerate(&keys, &mut |key| {
            if let Some(slot) = KEYS
                .iter()
                .position(|held| held.to_bytes() == key)
                .and_then(|at| present.get_mut(at))
            {
                *slot = true;
            }
        })?;
        let mut edited: Option<Chars> = None;
        for (present, key) in present.into_iter().zip(KEYS) {
            if !present {
                continue;
            }
            let Ok(value) = Chars::written(&mut |out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { uloc_getKeywordValue(id.ptr(), key.as_ptr(), out, capacity, status) }
            }) else {
                continue;
            };
            let replacement = if key == c"t" {
                Some(self.transformed(value.bytes())?)
            } else {
                self.subdivision(value.bytes())?
            };
            if let Some(replacement) = replacement {
                let next = edited
                    .as_ref()
                    .unwrap_or(id)
                    .keyword(key.as_ptr(), replacement.ptr())?;
                edited = Some(next);
            }
        }
        Ok(edited)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn subdivision(&self, value: &[u8]) -> Result<Option<Chars>, Error> {
        let Some(found) = Self::find(&self.subdivision, &Chars::of(value))? else {
            return Ok(None);
        };
        let first = found.split(|&byte| byte == b' ').next().unwrap_or_default();
        Ok(Some(match first.len() {
            2 => Chars::of([first, b"zzzz"].concat()),
            3..=8 => Chars::of(first),
            _ => Chars::of(""),
        }))
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn transformed(&self, value: &[u8]) -> Result<Chars, Error> {
        let key = transform_key(value, 0);
        let language = key.map_or(value.len(), |at| at.saturating_sub(1));
        let mut out = Vec::with_capacity(value.len() + 8);
        if language > 0 {
            let tag = value.get(..language).unwrap_or_default();
            let built = built(|builder| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { ulocbld_setLanguageTag(builder, tag.as_ptr().cast(), length(tag)) };
            })?;
            let canonical = match canonical_name(&built)? {
                Canonical::Known(name) => name,
                Canonical::Unknown(name) => self.replaced(name)?,
            };
            out.extend(language_tag(&canonical)?.bytes().to_ascii_lowercase());
        }
        let mut fields = Vec::new();
        let mut next = key;
        while let Some(start) = next {
            let dash = value
                .get(start..)
                .and_then(|rest| rest.iter().position(|&byte| byte == b'-'))
                .ok_or_else(|| failed(ILLEGAL_ARGUMENT))?
                + start;
            next = transform_key(value, dash);
            let end = next.map_or(value.len(), |next| next - 1);
            fields.push(value.get(start..end).unwrap_or_default());
        }
        fields.sort_unstable();
        for field in fields {
            if !out.is_empty() {
                out.push(b'-');
            }
            let mut halves = field.splitn(2, |&byte| byte == b'-');
            let (Some(key), Some(rest)) = (halves.next(), halves.next()) else {
                return Err(failed(ILLEGAL_ARGUMENT));
            };
            out.extend_from_slice(key);
            out.push(b'-');
            out.extend_from_slice(typed(Chars::of(key).c_str(), rest).bytes());
        }
        Ok(Chars::of(out))
    }
}

/// docs/spec/runtime/icu.yaml, Locales
fn transform_key(text: &[u8], from: usize) -> Option<usize> {
    let tkey = |subtag: &[u8]| matches!(subtag, [letter, digit] if letter.is_ascii_alphabetic() && digit.is_ascii_digit());
    let mut start = from;
    loop {
        let rest = text.get(start..)?;
        match rest.iter().position(|&byte| byte == b'-') {
            Some(at) => {
                if tkey(rest.get(..at).unwrap_or_default()) {
                    return Some(start);
                }
                start += at + 1;
            }
            None => return tkey(rest).then_some(start),
        }
    }
}
