//! A text container's rendered scalars as content-addressed pages: the device's paged, persistent
//! projection of one text field.
//!
//! The projection is derived. It is built from the engine that canonical history hydrates and is
//! verified page by page against the digests its root names; a page that does not hash to the
//! digest its parent names is refused, never served.
//!
//! Leaves follow the text order's chunks: each chunk's visible scalars are one or more leaves,
//! and interior pages hold chunk entries grouped by a boundary drawn from each chunk's label, so
//! an edit that writes one chunk rewrites that chunk's leaves, its interior page and the root —
//! the grouping of every other chunk stays where it was. A read from rank `start` walks root →
//! interior → leaf, skipping whole interiors, chunks and leaves by their counts.

use std::collections::HashMap;

use merge::engine::{MaterializedTextMark, MaterializedTextScalar};
use merge::protocol::CanonicalValue;
use merge::{OperationId, ScalarId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::StorageError;

/// The mean and the most scalars per leaf page, the mean chunks per interior page, and the most
/// one holds.
const LEAF: u64 = 128;
const LEAF_MOST: usize = 512;
const FANOUT: u128 = 32;
const MOST: usize = 128;

pub(crate) type PageDigest = [u8; 32];

/// Where a projection's pages live. A durable store answers by digest; a missing page is `None`.
pub(crate) trait PageStore {
    fn read(&self, digest: &PageDigest) -> Option<Vec<u8>>;
}

impl PageStore for HashMap<PageDigest, Vec<u8>> {
    fn read(&self, digest: &PageDigest) -> Option<Vec<u8>> {
        self.get(digest).cloned()
    }
}

#[derive(Serialize, Deserialize)]
struct Mark {
    key: String,
    operation: String,
    production: Option<String>,
    value: CanonicalValue,
}

#[derive(Serialize, Deserialize)]
struct Scalar {
    id: String,
    production: Option<(String, u16)>,
    value: char,
    marks: Vec<Mark>,
}

/// One child of the root or of a chunk entry: the scalars under it and its digest.
#[derive(Clone, Serialize, Deserialize)]
struct Child {
    count: usize,
    digest: String,
}

/// One order chunk's scalars: its label, its visible count, and the chunk page listing the
/// leaves that hold them.
#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    label: String,
    count: usize,
    digest: String,
}

/// The projection's root: its length and the interior pages under it, in order.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct TextRoot {
    length: usize,
    interiors: Vec<Child>,
}

fn digest(bytes: &[u8]) -> PageDigest {
    Sha256::new()
        .chain_update(b"text-projection/page")
        .chain_update(bytes)
        .finalize()
        .into()
}

fn unhex(text: &str) -> Result<Vec<u8>, StorageError> {
    merge::bytes::decode_hex(text).map_err(|_| corrupt("a page names a malformed identity"))
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, StorageError> {
    serde_json::to_vec(value)
        .map_err(|error| StorageError::Unsatisfiable(format!("page encoding: {error}")))
}

fn corrupt(reason: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("text projection refused: {reason}"))
}

/// Whether an interior page ends after the chunk `label`: drawn from the label alone, so where
/// one chunk is inserted or rewritten no other group moves.
fn boundary(label: u128) -> bool {
    let mixed = label ^ (label >> 64) ^ (label >> 32);
    mixed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 120 < 256 / FANOUT
}

/// Whether a leaf ends after the scalar `id`: drawn from the identity alone, so an insertion
/// inside a chunk rewrites the leaf it lands in and the leaves after it keep their digests.
fn leaf_boundary(id: &str) -> bool {
    let hash = Sha256::digest(id.as_bytes());
    u64::from_be_bytes(hash[..8].try_into().unwrap_or_default()) % LEAF == 0
}

/// Pages written while building, and the digests a build must not count as new.
pub(crate) struct Pages<'a> {
    pub(crate) written: &'a mut HashMap<PageDigest, Vec<u8>>,
}

impl Pages<'_> {
    fn put(&mut self, bytes: Vec<u8>) -> String {
        let key = digest(&bytes);
        self.written.insert(key, bytes);
        merge::bytes::hex(&key)
    }
}

impl TextRoot {
    /// Pages for a text of `chunks` (label, visible count) in order, whose scalars from a rank
    /// `scalars` answers, written to `pages`.
    pub(crate) fn build(
        chunks: &[(u128, usize)],
        scalars: impl Fn(usize, usize) -> Vec<MaterializedTextScalar>,
        pages: &mut HashMap<PageDigest, Vec<u8>>,
    ) -> Result<Self, StorageError> {
        let chunks = chunks
            .iter()
            .map(|(label, count)| (*label, *count, true))
            .collect::<Vec<_>>();
        Self::assemble(
            &chunks,
            &HashMap::new(),
            &HashMap::<PageDigest, Vec<u8>>::new(),
            scalars,
            &mut Pages { written: pages },
        )
    }

    /// The projection after an edit: a chunk not `written` since `previous` keeps its entry and
    /// leaves by digest, and only the written chunks' leaves, the interiors grouping them and the
    /// root are written anew.
    pub(crate) fn update(
        previous: &Self,
        store: &dyn PageStore,
        chunks: &[(u128, usize, bool)],
        scalars: impl Fn(usize, usize) -> Vec<MaterializedTextScalar>,
        pages: &mut HashMap<PageDigest, Vec<u8>>,
    ) -> Result<Self, StorageError> {
        let mut held = HashMap::new();
        for interior in &previous.interiors {
            for entry in fetch::<Vec<Entry>>(store, &interior.digest)? {
                held.insert(entry.label.clone(), entry);
            }
        }
        let root = Self::assemble(chunks, &held, store, scalars, &mut Pages { written: pages })?;
        // An interior page grouping only unchanged chunks is the one already stored.
        for interior in &previous.interiors {
            pages.remove(&named(&interior.digest)?);
        }
        Ok(root)
    }

    fn assemble(
        chunks: &[(u128, usize, bool)],
        held: &HashMap<String, Entry>,
        store: &dyn PageStore,
        scalars: impl Fn(usize, usize) -> Vec<MaterializedTextScalar>,
        pages: &mut Pages<'_>,
    ) -> Result<Self, StorageError> {
        let mut entries = Vec::with_capacity(chunks.len());
        let mut start = 0;
        for (label, count, written) in chunks {
            let name = format!("{label:032x}");
            let entry = match held.get(&name) {
                Some(entry) if !written && entry.count == *count => entry.clone(),
                previous => {
                    let mut leaves = Vec::new();
                    let mut leaf: Vec<Scalar> = Vec::new();
                    let mut flush = |leaf: &mut Vec<Scalar>| -> Result<(), StorageError> {
                        if !leaf.is_empty() {
                            let count = leaf.len();
                            leaves.push(Child {
                                count,
                                digest: pages.put(encode(&std::mem::take(leaf))?),
                            });
                        }
                        Ok(())
                    };
                    for scalar in scalars(start, *count) {
                        let ends = leaf_boundary(&scalar.scalar_id);
                        leaf.push(Scalar::from(scalar));
                        if ends || leaf.len() == LEAF_MOST {
                            flush(&mut leaf)?;
                        }
                    }
                    flush(&mut leaf)?;
                    let digest = pages.put(encode(&leaves)?);
                    // A leaf, or a chunk page, this chunk already held is stored; only the pages
                    // it did not are new.
                    if let Some(previous) = previous {
                        let held: Vec<Child> = fetch(store, &previous.digest).unwrap_or_default();
                        for page in held
                            .iter()
                            .map(|leaf| &leaf.digest)
                            .chain([&previous.digest])
                            .filter(|held| {
                                **held == digest || leaves.iter().any(|leaf| leaf.digest == **held)
                            })
                        {
                            if let Ok(page) = named(page) {
                                pages.written.remove(&page);
                            }
                        }
                    }
                    Entry {
                        digest,
                        label: name,
                        count: *count,
                    }
                }
            };
            start += count;
            entries.push((*label, entry));
        }
        let mut interiors = Vec::new();
        let mut group: Vec<Entry> = Vec::new();
        let flush = |group: &mut Vec<Entry>, interiors: &mut Vec<Child>, pages: &mut Pages<'_>| {
            if group.is_empty() {
                return Ok::<_, StorageError>(());
            }
            interiors.push(Child {
                count: group.iter().map(|entry| entry.count).sum(),
                digest: pages.put(encode(&std::mem::take(group))?),
            });
            Ok(())
        };
        for (label, entry) in entries {
            group.push(entry);
            if boundary(label) || group.len() == MOST {
                flush(&mut group, &mut interiors, pages)?;
            }
        }
        flush(&mut group, &mut interiors, pages)?;
        Ok(Self {
            length: start,
            interiors,
        })
    }

    pub(crate) fn length(&self) -> usize {
        self.length
    }

    /// Every page this root names, as digests.
    pub(crate) fn digests(&self, store: &dyn PageStore) -> Result<Vec<PageDigest>, StorageError> {
        let mut out = Vec::new();
        for interior in &self.interiors {
            out.push(named(&interior.digest)?);
            for entry in fetch::<Vec<Entry>>(store, &interior.digest)? {
                out.push(named(&entry.digest)?);
                for leaf in fetch::<Vec<Child>>(store, &entry.digest)? {
                    out.push(named(&leaf.digest)?);
                }
            }
        }
        Ok(out)
    }

    /// The scalars from rank `start` onward, read from `store` a page at a time. Each page is
    /// checked against the digest its parent names before any of it is served.
    pub(crate) fn scalars<'a>(
        &'a self,
        store: &'a dyn PageStore,
        start: usize,
    ) -> TextPageReader<'a> {
        TextPageReader {
            root: self,
            store,
            leaves: Vec::new().into_iter(),
            entries: Vec::new().into_iter(),
            leaf: Vec::new().into_iter(),
            next_interior: 0,
            skip: start,
            failed: false,
        }
    }
}

fn named(text: &str) -> Result<PageDigest, StorageError> {
    unhex(text)?
        .as_slice()
        .try_into()
        .map_err(|_| corrupt("a digest is not 32 bytes"))
}

fn fetch<T: for<'de> Deserialize<'de>>(
    store: &dyn PageStore,
    named: &str,
) -> Result<T, StorageError> {
    let expected = self::named(named)?;
    let bytes = store
        .read(&expected)
        .ok_or_else(|| corrupt("a named page is missing"))?;
    if digest(&bytes) != expected {
        return Err(corrupt(
            "a page does not hash to the digest its parent names",
        ));
    }
    serde_json::from_slice(&bytes).map_err(|_| corrupt("a page does not decode"))
}

/// A walk over a projection's scalars from one rank: whole interiors, chunks and leaves before
/// the start are skipped by their counts, never read.
pub(crate) struct TextPageReader<'a> {
    root: &'a TextRoot,
    store: &'a dyn PageStore,
    entries: std::vec::IntoIter<Entry>,
    leaves: std::vec::IntoIter<Child>,
    leaf: std::vec::IntoIter<Scalar>,
    next_interior: usize,
    skip: usize,
    failed: bool,
}

impl TextPageReader<'_> {
    fn advance(&mut self) -> Result<bool, StorageError> {
        loop {
            if let Some(child) = self.leaves.next() {
                if self.skip >= child.count {
                    self.skip -= child.count;
                    continue;
                }
                let mut scalars: Vec<Scalar> = fetch(self.store, &child.digest)?;
                scalars.drain(..self.skip);
                self.skip = 0;
                self.leaf = scalars.into_iter();
                return Ok(true);
            }
            if let Some(entry) = self.entries.next() {
                if self.skip >= entry.count {
                    self.skip -= entry.count;
                    continue;
                }
                self.leaves = fetch::<Vec<Child>>(self.store, &entry.digest)?.into_iter();
                continue;
            }
            let Some(child) = self.root.interiors.get(self.next_interior) else {
                return Ok(false);
            };
            self.next_interior += 1;
            if self.skip >= child.count {
                self.skip -= child.count;
                continue;
            }
            self.entries = fetch::<Vec<Entry>>(self.store, &child.digest)?.into_iter();
        }
    }
}

impl Iterator for TextPageReader<'_> {
    type Item = Result<MaterializedTextScalar, StorageError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        loop {
            if let Some(scalar) = self.leaf.next() {
                let decoded = scalar.decode();
                self.failed = decoded.is_err();
                return Some(decoded);
            }
            match self.advance() {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => {
                    self.failed = true;
                    return Some(Err(error));
                }
            }
        }
    }
}

impl From<MaterializedTextScalar> for Scalar {
    fn from(scalar: MaterializedTextScalar) -> Self {
        Self {
            id: scalar.scalar_id,
            production: scalar.production_scalar_id.map(|id| {
                (
                    merge::bytes::hex(id.operation_id.as_bytes()),
                    id.scalar_offset,
                )
            }),
            value: scalar.value,
            marks: scalar
                .marks
                .into_iter()
                .map(|mark| Mark {
                    key: mark.key,
                    operation: mark.operation_id,
                    production: mark
                        .production_operation_id
                        .map(|id| merge::bytes::hex(id.as_bytes())),
                    value: mark.value,
                })
                .collect(),
        }
    }
}

impl Scalar {
    fn decode(self) -> Result<MaterializedTextScalar, StorageError> {
        let operation = |text: &str| -> Result<OperationId, StorageError> {
            OperationId::try_from(unhex(text)?.as_slice())
                .map_err(|_| corrupt("a page names a malformed operation"))
        };
        Ok(MaterializedTextScalar {
            scalar_id: self.id,
            production_scalar_id: self
                .production
                .map(|(id, offset)| {
                    Ok::<_, StorageError>(ScalarId {
                        operation_id: operation(&id)?,
                        scalar_offset: offset,
                    })
                })
                .transpose()?,
            value: self.value,
            marks: self
                .marks
                .into_iter()
                .map(|mark| {
                    Ok(MaterializedTextMark {
                        key: mark.key,
                        operation_id: mark.operation,
                        production_operation_id: mark
                            .production
                            .as_deref()
                            .map(operation)
                            .transpose()?,
                        value: mark.value,
                    })
                })
                .collect::<Result<_, StorageError>>()?,
        })
    }
}

#[cfg(test)]
#[path = "text_pages_tests.rs"]
mod tests;
