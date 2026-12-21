//! docs/spec/storage/layout.md, Vectors

use super::Keys;
use super::key::{Fields, Key};
use super::search::{Filter, picked};
use crate::data::Data;
use crate::error::StorageError;

const RECORDS: u8 = 0;
const GROUPS: u8 = 1;
const CENTRE: u8 = 2;
const COUNT: u8 = 0;
const CHUNKS: u8 = 1;
/// docs/spec/storage/layout.md, Vectors
const CHUNK: u64 = 16;
/// docs/spec/storage/layout.md, Vectors
const HEAD: usize = 28;
/// docs/spec/storage/layout.md, Tagged
const NAN: u32 = 0x7fc0_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) name: String,
    pub(crate) field: String,
    pub(crate) dimensions: usize,
    pub(crate) filters: Vec<Filter>,
}

/// docs/spec/search/vector.yaml, Bound
#[derive(Clone, Debug)]
pub(crate) struct Coded {
    scale: f32,
    error: f32,
    norm: u32,
    own: [f32; 2],
    code: Vec<i8>,
}

/// docs/spec/search/vector.yaml, Indexed
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) normalized: Vec<f32>,
    pub(crate) filters: Vec<Vec<u8>>,
}

impl Entry {
    /// docs/spec/search/vector.yaml, Indexed
    fn same_vector(&self, other: &Self) -> bool {
        self.normalized.len() == other.normalized.len()
            && self
                .normalized
                .iter()
                .zip(&other.normalized)
                .all(|(a, b)| a.to_bits() == b.to_bits())
    }
}

/// docs/spec/search/vector.yaml, Indexed
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.filters == other.filters && self.same_vector(other)
    }
}

/// docs/spec/search/vector.yaml, Indexed
pub(crate) fn narrowed(value: &[u8], dimensions: usize) -> Result<Option<Vec<f32>>, StorageError> {
    let Some(elements) = floats(value, dimensions) else {
        value::Value::decode(value).map_err(crate::data::unread)?;
        return Ok(None);
    };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "docs/spec/search/vector.yaml, Indexed"
    )]
    Ok(Some(
        elements
            .iter()
            .map(|[_, a, b, c, d, e, f, g, h]| {
                f64::from_le_bytes([*a, *b, *c, *d, *e, *f, *g, *h]) as f32
            })
            .collect(),
    ))
}

/// docs/spec/search/vector.yaml, Indexed
fn floats(value: &[u8], dimensions: usize) -> Option<&[[u8; 9]]> {
    let mut input = value::Reader::new(value);
    if input.byte().ok()? != value::Tag::ARRAY || input.count().ok()? != dimensions {
        return None;
    }
    let (elements, _) = input
        .take(dimensions.checked_mul(9)?)
        .ok()?
        .as_chunks::<9>();
    input.finish().ok()?;
    elements
        .iter()
        .all(|[tag, ..]| *tag == value::Tag::FLOAT64)
        .then_some(elements)
}

/// docs/spec/search/vector.yaml, Score
pub(crate) fn normalize(vector: &mut [f32]) {
    let squares = vector
        .iter()
        .fold(0f64, |sum, x| sum + f64::from(*x) * f64::from(*x));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "docs/spec/search/vector.yaml, Score"
    )]
    let length = squares as f32;
    if length < f32::EPSILON {
        return;
    }
    let length = length.sqrt();
    for x in vector {
        *x /= length;
    }
}

/// docs/spec/search/vector.yaml, Score; docs/spec/search/parity.yaml, Summed
pub(crate) fn score(query: &[f32], row: &[f32]) -> f32 {
    let sum = query
        .iter()
        .zip(row)
        .fold(0f64, |sum, (q, v)| sum + f64::from(*q) * f64::from(*v));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "docs/spec/search/vector.yaml, Score"
    )]
    let score = sum as f32;
    if score.is_nan() {
        f32::from_bits(NAN)
    } else {
        score
    }
}

/// docs/spec/search/vector.yaml, Bound
fn quantize(centred: &[f64], levels: f64) -> (f32, f32, Vec<i32>) {
    if !centred.iter().all(|x| x.is_finite()) {
        return (0.0, f32::INFINITY, vec![0; centred.len()]);
    }
    let largest = centred.iter().fold(0f64, |held, x| held.max(x.abs()));
    if largest == 0.0 {
        return (0.0, 0.0, vec![0; centred.len()]);
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "docs/spec/search/vector.yaml, Bound"
    )]
    let scale = (largest / levels) as f32;
    let mut error = 0f64;
    let code = centred
        .iter()
        .map(|x| {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "docs/spec/search/vector.yaml, Bound"
            )]
            let c = (x / f64::from(scale)).round().clamp(-levels, levels) as i32;
            // docs/spec/search/vector.yaml, Bound
            error = error.max((x - f64::from(scale) * f64::from(c)).abs());
            c
        })
        .collect();
    (
        scale,
        up(add_up(error, mul_up(largest, f64::EPSILON))),
        code,
    )
}

/// docs/spec/search/vector.yaml, Bound
fn centred(vector: &[f32], centre: &[f32]) -> Vec<f64> {
    vector
        .iter()
        .zip(centre)
        .map(|(x, m)| f64::from(*x) - f64::from(*m))
        .collect()
}

/// docs/spec/search/vector.yaml, Bound
fn summed(products: &mut dyn Iterator<Item = f64>, terms: usize) -> (f64, f64) {
    let (sum, total) = products.fold((0f64, 0f64), |(sum, total), product| {
        (sum + product, add_up(total, product.abs()))
    });
    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/search/vector.yaml, Bound"
    )]
    let error = mul_up(total, mul_up(terms as f64 + 2.0, f64::EPSILON));
    (sum, error)
}

fn up(value: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "docs/spec/search/vector.yaml, Bound"
    )]
    let rounded = value as f32;
    if f64::from(rounded) < value {
        rounded.next_up()
    } else {
        rounded
    }
}

fn down(value: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "docs/spec/search/vector.yaml, Bound"
    )]
    let rounded = value as f32;
    if f64::from(rounded) > value {
        rounded.next_down()
    } else {
        rounded
    }
}

impl Coded {
    /// docs/spec/search/vector.yaml, Bound; docs/spec/storage/layout.md, Vectors
    pub(crate) fn new(normalized: &[f32], centre: &[f32]) -> Self {
        let centred = centred(normalized, centre);
        let (scale, error, code) = quantize(&centred, 127.0);
        let code: Vec<i8> = code
            .into_iter()
            .map(|c| i8::try_from(c).unwrap_or_default())
            .collect();
        let norm = code.iter().map(|c| u32::from(c.unsigned_abs())).sum();
        let own = if error.is_finite() {
            let (sum, error) = summed(
                &mut centre.iter().zip(&centred).map(|(m, w)| f64::from(*m) * w),
                centred.len(),
            );
            [down((sum - error).next_down()), up((sum + error).next_up())]
        } else {
            [0.0; 2]
        };
        Self {
            scale,
            error,
            norm,
            own,
            code,
        }
    }

    fn encode(&self, number: u64, out: &mut Vec<u8>) {
        out.extend_from_slice(&number.to_be_bytes());
        out.extend_from_slice(&self.scale.to_bits().to_be_bytes());
        out.extend_from_slice(&self.error.to_bits().to_be_bytes());
        out.extend_from_slice(&self.norm.to_be_bytes());
        for bound in self.own {
            out.extend_from_slice(&bound.to_bits().to_be_bytes());
        }
        out.extend(self.code.iter().map(|c| c.cast_unsigned()));
    }
}

/// docs/spec/search/vector.yaml, Score
pub(crate) struct Query {
    pub(crate) normalized: Vec<f32>,
}

/// docs/spec/search/vector.yaml, Bound
pub(crate) struct Centred {
    quantized: Option<Quantized>,
}

/// docs/spec/search/vector.yaml, Bound
struct Quantized {
    scale: f64,
    code: Vec<i8>,
    by_error: f64,
    by_norm: f64,
    base: [f64; 2],
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    wide: bool,
}

/// docs/spec/search/vector.yaml, Bound
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    pub(crate) lower: f32,
    pub(crate) upper: f32,
}

fn add_up(a: f64, b: f64) -> f64 {
    (a + b).next_up()
}

fn mul_up(a: f64, b: f64) -> f64 {
    (a * b).next_up()
}

/// docs/spec/search/vector.yaml, Bound
#[expect(clippy::inline_always, reason = "docs/spec/search/vector.yaml, Bound")]
#[inline(always)]
fn dot(query: &[i8], code: &[u8]) -> i32 {
    query
        .iter()
        .zip(code)
        .map(|(q, v)| i32::from(*q) * i32::from(v.cast_signed()))
        .sum()
}

/// docs/spec/search/vector.yaml, Bound
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[expect(clippy::inline_always, reason = "docs/spec/search/vector.yaml, Bound")]
#[inline(always)]
fn blocks<'a>(query: &'a [i8], code: &'a [u8]) -> (&'a [[i8; 128]], &'a [[u8; 128]], i32) {
    let len = query.len().min(code.len());
    let (queries, query_rest) = query.split_at(len).0.as_chunks::<128>();
    let (codes, code_rest) = code.split_at(len).0.as_chunks::<128>();
    (queries, codes, dot(query_rest, code_rest))
}

/// docs/spec/search/vector.yaml, Bound
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "dotprod")]
fn wide(query: &[i8], code: &[u8]) -> i32 {
    use std::arch::aarch64::{int8x16_t, vaddq_s32, vaddvq_s32, vdotq_s32, vdupq_n_s32};
    let (queries, codes, rest) = blocks(query, code);
    let mut sums = [vdupq_n_s32(0); 8];
    for (query, code) in queries.iter().zip(codes) {
        // SAFETY: docs/spec/search/vector.yaml, Bound
        let (query, code) = unsafe {
            (
                std::mem::transmute::<[i8; 128], [int8x16_t; 8]>(*query),
                std::mem::transmute::<[u8; 128], [int8x16_t; 8]>(*code),
            )
        };
        for (sum, (query, code)) in sums.iter_mut().zip(query.into_iter().zip(code)) {
            *sum = vdotq_s32(*sum, query, code);
        }
    }
    let [s0, s1, s2, s3, s4, s5, s6, s7] = sums;
    let sum = vaddq_s32(
        vaddq_s32(vaddq_s32(s0, s1), vaddq_s32(s2, s3)),
        vaddq_s32(vaddq_s32(s4, s5), vaddq_s32(s6, s7)),
    );
    vaddvq_s32(sum) + rest
}

/// docs/spec/search/vector.yaml, Bound
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn wide(query: &[i8], code: &[u8]) -> i32 {
    use std::arch::x86_64::{
        __m256i, _mm_add_epi32, _mm_cvtsi128_si32, _mm_hadd_epi32, _mm256_abs_epi8,
        _mm256_add_epi32, _mm256_castsi256_si128, _mm256_extracti128_si256, _mm256_madd_epi16,
        _mm256_maddubs_epi16, _mm256_set1_epi16, _mm256_setzero_si256, _mm256_sign_epi8,
    };
    let (queries, codes, rest) = blocks(query, code);
    let ones = _mm256_set1_epi16(1);
    let mut sums = [_mm256_setzero_si256(); 4];
    for (query, code) in queries.iter().zip(codes) {
        // SAFETY: docs/spec/search/vector.yaml, Bound
        let (query, code) = unsafe {
            (
                std::mem::transmute::<[i8; 128], [__m256i; 4]>(*query),
                std::mem::transmute::<[u8; 128], [__m256i; 4]>(*code),
            )
        };
        for (sum, (query, code)) in sums.iter_mut().zip(query.into_iter().zip(code)) {
            let pairs = _mm256_maddubs_epi16(_mm256_abs_epi8(code), _mm256_sign_epi8(query, code));
            *sum = _mm256_add_epi32(*sum, _mm256_madd_epi16(pairs, ones));
        }
    }
    let [s0, s1, s2, s3] = sums;
    let sum = _mm256_add_epi32(_mm256_add_epi32(s0, s1), _mm256_add_epi32(s2, s3));
    let half = _mm_add_epi32(
        _mm256_castsi256_si128(sum),
        _mm256_extracti128_si256::<1>(sum),
    );
    let quarter = _mm_hadd_epi32(half, half);
    _mm_cvtsi128_si32(_mm_hadd_epi32(quarter, quarter)) + rest
}

/// docs/spec/search/vector.yaml, Bound
fn detected() -> bool {
    #[cfg(target_arch = "aarch64")]
    return std::arch::is_aarch64_feature_detected!("dotprod");
    #[cfg(target_arch = "x86_64")]
    return std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    false
}

/// docs/spec/search/vector.yaml, Bound
#[cfg(feature = "counters")]
#[must_use]
pub fn dotted(query: &[i8], code: &[u8]) -> [i32; 2] {
    let quantized = Quantized {
        scale: 0.0,
        code: query.to_vec(),
        by_error: 0.0,
        by_norm: 0.0,
        base: [0.0; 2],
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        wide: detected(),
    };
    [quantized.dot(code), dot(query, code)]
}

impl Quantized {
    /// docs/spec/search/vector.yaml, Bound
    fn dot(&self, code: &[u8]) -> i32 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        if self.wide {
            // SAFETY: docs/spec/search/vector.yaml, Bound
            return unsafe { wide(&self.code, code) };
        }
        dot(&self.code, code)
    }
}

impl Query {
    pub(crate) fn new(mut vector: Vec<f32>) -> Self {
        normalize(&mut vector);
        Self { normalized: vector }
    }

    /// docs/spec/search/vector.yaml, Bound
    pub(crate) fn centred(&self, centre: &[f32]) -> Centred {
        let vector = &self.normalized;
        let centred = centred(vector, centre);
        let (scale, error, code) = quantize(&centred, 127.0);
        if !error.is_finite() {
            return Centred { quantized: None };
        }
        let largest = vector
            .iter()
            .fold(0f64, |held, x| held.max(f64::from(x.abs())));
        let norm = vector
            .iter()
            .fold(0f64, |held, x| add_up(held, f64::from(x.abs())));
        let spread = centred.iter().fold(0f64, |held, x| add_up(held, x.abs()));
        let (base, base_error) = summed(
            &mut vector
                .iter()
                .zip(centre)
                .map(|(q, m)| f64::from(*q) * f64::from(*m)),
            vector.len(),
        );
        let across = vector.iter().zip(centre).fold(0f64, |held, (q, m)| {
            add_up(held, (f64::from(*q) * f64::from(*m)).abs())
        });
        #[expect(
            clippy::cast_precision_loss,
            reason = "docs/spec/search/vector.yaml, Bound"
        )]
        let summed = mul_up(2.0 * vector.len() as f64, f64::EPSILON / 2.0);
        let widen = add_up(base_error, mul_up(summed, across));
        Centred {
            quantized: Some(Quantized {
                scale: f64::from(scale),
                code: code
                    .into_iter()
                    .map(|c| i8::try_from(c).unwrap_or_default())
                    .collect(),
                by_error: add_up(
                    mul_up(spread, add_up(1.0, f64::EPSILON)),
                    mul_up(summed, norm),
                ),
                by_norm: add_up(f64::from(error), mul_up(summed, largest)),
                base: [(base - widen).next_down(), (base + widen).next_up()],
                #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
                wide: detected(),
            }),
        }
    }
}

impl Centred {
    /// docs/spec/search/vector.yaml, Bound
    fn bounds(
        &self,
        scale: f32,
        error: f32,
        norm: u32,
        own: [f32; 2],
        code: &[u8],
    ) -> Option<Bounds> {
        let query = self.quantized.as_ref().filter(|_| error.is_finite())?;
        let dot = query.dot(code);
        let product = query.scale * f64::from(scale) * f64::from(dot);
        let dequantized = mul_up(f64::from(scale), f64::from(norm));
        let widen = add_up(
            mul_up(f64::from(error), query.by_error),
            mul_up(dequantized, query.by_norm),
        );
        let [base_low, base_high] = query.base;
        let [own_low, own_high] = own.map(f64::from);
        let low = (((base_low + own_low).next_down() + product.next_down()).next_down() - widen)
            .next_down();
        let high =
            (((base_high + own_high).next_up() + product.next_up()).next_up() + widen).next_up();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "docs/spec/search/vector.yaml, Bound"
        )]
        Some(Bounds {
            lower: low as f32,
            upper: high as f32,
        })
    }
}

impl Layout {
    /// docs/spec/search/vector.yaml, Indexed, Filter
    pub(crate) fn entry(
        &self,
        fields: &mut dyn Iterator<Item = (&str, &[u8])>,
    ) -> Result<Option<Entry>, StorageError> {
        let (vector, filters) = picked(&self.field, &self.filters, fields)?;
        let Some(mut vector) = vector
            .map(|vector| narrowed(vector, self.dimensions))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        normalize(&mut vector);
        Ok(Some(Entry {
            normalized: vector,
            filters,
        }))
    }

    /// docs/spec/search/vector.yaml, Score
    pub(crate) fn normalized(
        &self,
        fields: &mut dyn Iterator<Item = (&str, &[u8])>,
    ) -> Result<Option<Vec<f32>>, StorageError> {
        let mut value = None;
        for (name, held) in fields {
            if Data::head(&self.field) == name {
                value = Data::at(&self.field, held).map_err(crate::data::unread)?;
            }
        }
        let Some(mut vector) = value
            .map(|value| narrowed(value, self.dimensions))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        normalize(&mut vector);
        Ok(Some(vector))
    }
}

/// docs/spec/storage/layout.md, Vectors
#[derive(Clone, Copy, Debug)]
pub(crate) enum Group<'v> {
    All,
    Filter(usize, &'v [u8]),
}

pub(crate) struct Vectors<'k, 't> {
    keys: &'k mut Keys<'t>,
    base: Key,
    table: &'k str,
    dimensions: usize,
}

pub(crate) struct Slot<'c> {
    pub(crate) number: u64,
    scale: f32,
    error: f32,
    norm: u32,
    own: [f32; 2],
    code: &'c [u8],
}

impl Slot<'_> {
    pub(crate) fn bounds(&self, query: &Centred) -> Option<Bounds> {
        query.bounds(self.scale, self.error, self.norm, self.own, self.code)
    }
}

fn slot(entry: &[u8]) -> Result<Slot<'_>, StorageError> {
    let (number, rest) = entry.split_first_chunk::<8>().ok_or_else(corrupt)?;
    let (scale, rest) = rest.split_first_chunk::<4>().ok_or_else(corrupt)?;
    let (error, rest) = rest.split_first_chunk::<4>().ok_or_else(corrupt)?;
    let (norm, rest) = rest.split_first_chunk::<4>().ok_or_else(corrupt)?;
    let (low, rest) = rest.split_first_chunk::<4>().ok_or_else(corrupt)?;
    let (high, code) = rest.split_first_chunk::<4>().ok_or_else(corrupt)?;
    let float = |bytes: &[u8; 4]| f32::from_bits(u32::from_be_bytes(*bytes));
    Ok(Slot {
        number: u64::from_be_bytes(*number),
        scale: float(scale),
        error: float(error),
        norm: u32::from_be_bytes(*norm),
        own: [float(low), float(high)],
        code,
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt() -> StorageError {
    StorageError::corrupt("a vector index entry", "a malformed entry".to_owned())
}

impl<'k, 't> Vectors<'k, 't> {
    pub(crate) fn new(
        keys: &'k mut Keys<'t>,
        base: Key,
        table: &'k str,
        dimensions: usize,
    ) -> Self {
        Self {
            keys,
            base,
            table,
            dimensions,
        }
    }

    fn group(&self, group: Group<'_>) -> Key {
        let key = self.base.clone().tag(GROUPS);
        match group {
            Group::All => key.ordinal(0),
            Group::Filter(position, value) => key.ordinal(1 + position as u64).bytes(value),
        }
    }

    fn record_key(&self, number: u64) -> Key {
        self.base.clone().tag(RECORDS).ordinal(number)
    }

    /// docs/spec/search/vector.yaml, Centre
    pub(crate) fn centre(&mut self) -> Result<Option<Vec<f32>>, StorageError> {
        let dimensions = self.dimensions;
        self.keys.decoded(self.base.clone().tag(CENTRE), |value| {
            let (floats, rest) = value.as_chunks::<4>();
            if !rest.is_empty() || floats.len() != dimensions {
                return Err(corrupt());
            }
            Ok(floats
                .iter()
                .map(|bytes| f32::from_bits(u32::from_be_bytes(*bytes)))
                .collect())
        })
    }

    /// docs/spec/search/vector.yaml, Centre
    fn opened(&mut self, normalized: &[f32]) -> Vec<f32> {
        let centre = if normalized.iter().all(|x| x.is_finite()) {
            normalized.to_vec()
        } else {
            vec![0.0; normalized.len()]
        };
        let mut value = Vec::with_capacity(4 * centre.len());
        for x in &centre {
            value.extend_from_slice(&x.to_bits().to_be_bytes());
        }
        let key = self.base.clone().tag(CENTRE);
        self.keys.write(key, value);
        centre
    }

    fn slots(&mut self, number: u64) -> Result<Option<Vec<u64>>, StorageError> {
        let table = self.table;
        self.keys.decoded(self.record_key(number), |value| {
            let mut fields = Fields::new(value, 0);
            super::documents::read_id(&mut fields, table)?;
            let mut input = value::Reader::new(fields.rest());
            let mut slots = Vec::new();
            while !input.rest().is_empty() {
                slots.push(input.u64().map_err(|_| corrupt())?);
            }
            Ok(slots)
        })
    }

    fn record(&mut self, (number, id): (u64, &str), slots: &[u64]) {
        let mut value = super::documents::id_field(Key::default(), self.table, id).into_bytes();
        for slot in slots {
            value::Writer::varint(&mut value, *slot);
        }
        let key = self.record_key(number);
        self.keys.write(key, value);
    }

    fn count(&mut self, group: &Key) -> Result<u64, StorageError> {
        let mut count = Ok(0);
        self.keys
            .read_with(group.clone().tag(COUNT), &mut |value| {
                let mut input = value::Reader::new(value);
                count = input.u64().map_err(|_| corrupt());
            })?;
        count
    }

    /// docs/spec/storage/layout.md, Vectors
    fn held_slots(&mut self, number: u64, was: &Entry) -> Result<Vec<u64>, StorageError> {
        self.slots(number)?
            .filter(|slots| slots.len() == 1 + was.filters.len())
            .ok_or_else(corrupt)
    }

    /// docs/spec/storage/layout.md, Vectors, Unstaged
    fn held(&mut self, group: &Key, chunk: u64, rows: u64) -> Result<&mut Vec<u8>, StorageError> {
        let width = HEAD + self.dimensions;
        let held = self
            .keys
            .chunk(group.clone().tag(CHUNKS).ordinal(chunk).into_bytes())?;
        if usize::try_from(rows)
            .ok()
            .and_then(|rows| rows.checked_mul(width))
            != Some(held.len())
        {
            return Err(corrupt());
        }
        Ok(held)
    }

    /// docs/spec/storage/layout.md, Vectors
    fn enter(&mut self, group: Group<'_>, number: u64, coded: &Coded) -> Result<u64, StorageError> {
        let group = self.group(group);
        let count = self.count(&group)?;
        coded.encode(number, self.held(&group, count / CHUNK, count % CHUNK)?);
        let mut value = Vec::new();
        value::Writer::varint(&mut value, count + 1);
        self.keys.write(group.tag(COUNT), value);
        Ok(count)
    }

    /// docs/spec/storage/layout.md, Vectors
    fn leave(&mut self, group: Group<'_>, position: usize, slot: u64) -> Result<(), StorageError> {
        let group = self.group(group);
        let count = self.count(&group)?;
        let last = count.checked_sub(1).ok_or_else(corrupt)?;
        if slot > last {
            return Err(corrupt());
        }
        let width = HEAD + self.dimensions;
        let tail = self.held(&group, last / CHUNK, last % CHUNK + 1)?;
        let moved = tail.split_off(tail.len() - width);
        if slot != last {
            let rows = if slot / CHUNK == last / CHUNK {
                last % CHUNK
            } else {
                CHUNK
            };
            let at = usize::try_from(slot % CHUNK).map_err(|_| corrupt())? * width;
            self.held(&group, slot / CHUNK, rows)?
                .get_mut(at..at + width)
                .ok_or_else(corrupt)?
                .copy_from_slice(&moved);
            let number = slot_number(&moved)?;
            let mut slots = self.slots(number)?.ok_or_else(corrupt)?;
            *slots.get_mut(position).ok_or_else(corrupt)? = slot;
            let id = self.id(number)?;
            self.record((number, &id), &slots);
        }
        if last == 0 {
            self.keys.delete(group.tag(COUNT));
        } else {
            let mut value = Vec::new();
            value::Writer::varint(&mut value, last);
            self.keys.write(group.tag(COUNT), value);
        }
        Ok(())
    }

    fn id(&mut self, number: u64) -> Result<String, StorageError> {
        let table = self.table;
        self.keys
            .decoded(self.record_key(number), |value| {
                super::documents::read_id(&mut Fields::new(value, 0), table)
            })?
            .ok_or_else(corrupt)
    }

    /// docs/spec/storage/layout.md, Vectors
    fn overwrite(
        &mut self,
        group: Group<'_>,
        slot: u64,
        number: u64,
        coded: &Coded,
    ) -> Result<(), StorageError> {
        let group = self.group(group);
        let count = self.count(&group)?;
        if slot >= count {
            return Err(corrupt());
        }
        let first = slot / CHUNK * CHUNK;
        let mut entry = Vec::with_capacity(HEAD + coded.code.len());
        coded.encode(number, &mut entry);
        let at = usize::try_from(slot % CHUNK).map_err(|_| corrupt())? * entry.len();
        self.held(&group, slot / CHUNK, (count - first).min(CHUNK))?
            .get_mut(at..at + entry.len())
            .ok_or_else(corrupt)?
            .copy_from_slice(&entry);
        Ok(())
    }

    /// docs/spec/search/cost.yaml, Write; docs/spec/storage/layout.md, Vectors
    pub(crate) fn write(
        &mut self,
        row: (u64, &str),
        was: Option<&Entry>,
        now: Option<&Entry>,
    ) -> Result<(), StorageError> {
        let number = row.0;
        match (was, now) {
            (None, None) => Ok(()),
            (Some(was), Some(now)) if was == now => Ok(()),
            (None, Some(now)) => {
                let centre = match self.centre()? {
                    Some(centre) => centre,
                    None => self.opened(&now.normalized),
                };
                let coded = Coded::new(&now.normalized, &centre);
                let mut slots = vec![self.enter(Group::All, number, &coded)?];
                for (position, value) in now.filters.iter().enumerate() {
                    slots.push(self.enter(Group::Filter(position, value), number, &coded)?);
                }
                self.record(row, &slots);
                Ok(())
            }
            (Some(was), None) => {
                let slots = self.held_slots(number, was)?;
                let groups = std::iter::once(Group::All).chain(
                    was.filters
                        .iter()
                        .enumerate()
                        .map(|(position, value)| Group::Filter(position, value)),
                );
                for (position, (group, slot)) in groups.zip(&slots).enumerate() {
                    self.leave(group, position, *slot)?;
                }
                let key = self.record_key(number);
                self.keys.delete(key);
                if self.count(&self.group(Group::All))? == 0 {
                    let key = self.base.clone().tag(CENTRE);
                    self.keys.delete(key);
                }
                Ok(())
            }
            (Some(was), Some(now)) => {
                let held = self.held_slots(number, was)?;
                let mut slots = held.clone();
                let centre = self.centre()?.ok_or_else(corrupt)?;
                let coded = Coded::new(&now.normalized, &centre);
                let vector = !was.same_vector(now);
                if vector {
                    let all = *slots.first().ok_or_else(corrupt)?;
                    self.overwrite(Group::All, all, number, &coded)?;
                }
                for (field, (old, new)) in was.filters.iter().zip(&now.filters).enumerate() {
                    let position = field + 1;
                    let slot = *slots.get(position).ok_or_else(corrupt)?;
                    if old == new {
                        if vector {
                            self.overwrite(Group::Filter(field, new), slot, number, &coded)?;
                        }
                        continue;
                    }
                    self.leave(Group::Filter(field, old), position, slot)?;
                    slots[position] = self.enter(Group::Filter(field, new), number, &coded)?;
                }
                if slots != held {
                    self.record(row, &slots);
                }
                Ok(())
            }
        }
    }

    /// docs/spec/search/cost.yaml, Search
    pub(crate) fn scan(
        &mut self,
        group: Group<'_>,
        visit: &mut dyn FnMut(&Slot<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.keys.chunks_stage();
        let group = self.group(group).tag(CHUNKS);
        let width = HEAD + self.dimensions;
        self.keys.resident(group.as_bytes(), &mut |codes| {
            if codes.len() % width != 0 {
                return Err(corrupt());
            }
            for entry in codes.chunks_exact(width) {
                visit(&slot(entry)?)?;
            }
            Ok(())
        })
    }

    pub(crate) fn named(&mut self, number: u64) -> Result<String, StorageError> {
        self.id(number)
    }
}

/// docs/spec/storage/layout.md, Unstaged
#[derive(Default)]
#[cfg_attr(
    not(feature = "counters"),
    expect(unreachable_pub, reason = "docs/spec/storage/layout.md, Unstaged")
)]
pub struct Unstaged {
    chunks: std::collections::BTreeMap<Vec<u8>, Vec<u8>>,
}

impl Unstaged {
    /// docs/spec/storage/layout.md, Unstaged
    pub(crate) fn stage(&mut self, txn: &mut lsm::Transaction) {
        for (key, chunk) in std::mem::take(&mut self.chunks) {
            if chunk.is_empty() {
                txn.delete(key);
            } else {
                txn.write(key, chunk);
            }
        }
    }

    /// docs/spec/storage/layout.md, Unstaged
    pub(crate) fn clear(&mut self) {
        self.chunks.clear();
    }
}

impl Keys<'_> {
    /// docs/spec/storage/layout.md, Unstaged
    pub(crate) fn chunk(&mut self, key: Vec<u8>) -> Result<&mut Vec<u8>, StorageError> {
        if !self.chunks.chunks.contains_key(&key) {
            let mut held = Vec::new();
            self.read_with(key.as_slice(), &mut |value| held.extend_from_slice(value))?;
            return Ok(self.chunks.chunks.entry(key).or_insert(held));
        }
        self.chunks.chunks.get_mut(&key).ok_or_else(corrupt)
    }

    /// docs/spec/storage/layout.md, Unstaged
    pub(crate) fn chunks_stage(&mut self) {
        self.chunks.stage(self.txn);
    }

    /// docs/spec/storage/layout.md, Unstaged
    pub(crate) fn chunks_take(&mut self) -> Unstaged {
        std::mem::take(&mut self.chunks)
    }
}

/// docs/spec/search/vector.yaml, Resident
#[derive(Default)]
pub(crate) struct Resident {
    chunks: Vec<Box<[u8]>>,
}

/// docs/spec/search/vector.yaml, Resident
#[derive(Default)]
pub(crate) struct Residents {
    groups: rustc_hash::FxHashMap<Vec<u8>, Resident>,
}

impl Residents {
    pub(crate) fn get(&self, chunks: &[u8]) -> Option<&Resident> {
        self.groups.get(chunks)
    }

    pub(crate) fn admit(&mut self, chunks: &[u8], held: Resident) {
        self.groups.insert(chunks.to_vec(), held);
    }

    /// docs/spec/search/vector.yaml, Pressure
    pub(crate) fn release(&mut self) {
        self.groups = rustc_hash::FxHashMap::default();
    }

    /// docs/spec/search/vector.yaml, Resident
    #[cfg(feature = "counters")]
    pub(crate) fn bytes(&self) -> usize {
        self.groups
            .values()
            .flat_map(|held| &held.chunks)
            .map(|chunk| chunk.len())
            .sum()
    }

    /// docs/spec/search/vector.yaml, Resident; docs/spec/storage/layout.md, Vectors
    pub(crate) fn committing(&mut self, txn: &lsm::Transaction) {
        let mut upper = Vec::new();
        self.groups.retain(|chunks, held| {
            super::key::end(chunks, &mut upper);
            let mut whole = true;
            let staged = txn.staged_points(chunks, &upper, &mut |key, value| {
                whole &= key
                    .get(chunks.len()..)
                    .and_then(|rest| Fields::new(rest, 0).ordinal().ok())
                    .and_then(|ordinal| usize::try_from(ordinal).ok())
                    .is_some_and(|ordinal| held.patch(ordinal, value));
            });
            staged && whole
        });
    }
}

impl Resident {
    /// docs/spec/search/vector.yaml, Resident
    pub(crate) fn push(&mut self, chunk: &[u8]) {
        self.chunks.push(chunk.into());
    }

    /// docs/spec/search/vector.yaml, Resident
    pub(crate) fn chunks(&self) -> impl Iterator<Item = &[u8]> {
        self.chunks.iter().map(|chunk| &**chunk)
    }

    /// docs/spec/storage/layout.md, Vectors
    fn patch(&mut self, ordinal: usize, chunk: Option<&[u8]>) -> bool {
        match (chunk, ordinal.cmp(&self.chunks.len())) {
            (None, _) => self.chunks.truncate(ordinal),
            (Some(chunk), std::cmp::Ordering::Less) => self.chunks[ordinal] = chunk.into(),
            (Some(chunk), std::cmp::Ordering::Equal) => self.chunks.push(chunk.into()),
            (Some(_), std::cmp::Ordering::Greater) => return false,
        }
        true
    }
}

fn slot_number(entry: &[u8]) -> Result<u64, StorageError> {
    Ok(slot(entry)?.number)
}
