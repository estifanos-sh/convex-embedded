//! A text container's rendered scalars as content-addressed pages: the device's paged, persistent
//! projection of one text field.
//!
//! The projection is derived. It is built from the engine that canonical history hydrates and is
//! verified page by page against the digests its root names; a page that does not hash to the
//! digest its parent names is refused, never served. A read from rank `start` walks root →
//! interior → leaf and then the leaves after it, so opening a field and reading its first page
//! costs a constant number of pages whatever the text's length.

use std::collections::HashMap;

use merge::engine::{MaterializedTextMark, MaterializedTextScalar};
use merge::protocol::CanonicalValue;
use merge::{OperationId, ScalarId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::StorageError;

/// Scalars per leaf page and leaves per interior page.
const LEAF: usize = 128;
const FANOUT: usize = 64;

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

/// One child of an interior page or of the root: the scalars under it and its digest.
#[derive(Clone, Serialize, Deserialize)]
struct Child {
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

impl TextRoot {
    /// Pages for `scalars` in rank order, written to `pages`, and the root that names them.
    pub(crate) fn build(
        scalars: impl Iterator<Item = MaterializedTextScalar>,
        pages: &mut HashMap<PageDigest, Vec<u8>>,
    ) -> Result<Self, StorageError> {
        let leaves = Self::leaves(scalars, pages)?;
        Self::from_leaves(&leaves, pages)
    }

    /// The projection after changes at visible ranks `unprojected` and beyond: `previous`'s leaves
    /// wholly before that rank are kept by digest, and the rest are rebuilt from `scalars`, which
    /// answers the text from a rank. Without a previous root every page is rebuilt.
    pub(crate) fn update<I: Iterator<Item = MaterializedTextScalar>>(
        previous: Option<&Self>,
        store: &dyn PageStore,
        unprojected: usize,
        scalars: impl FnOnce(usize) -> I,
        pages: &mut HashMap<PageDigest, Vec<u8>>,
    ) -> Result<Self, StorageError> {
        let mut kept: Vec<Child> = Vec::new();
        let mut start = 0;
        if let Some(previous) = previous.filter(|_| unprojected > 0) {
            'interiors: for interior in &previous.interiors {
                if start + interior.count <= unprojected {
                    let children: Vec<Child> = fetch(store, &interior.digest)?;
                    start += interior.count;
                    kept.extend(children);
                    continue;
                }
                for child in fetch::<Vec<Child>>(store, &interior.digest)? {
                    if start + child.count > unprojected {
                        break 'interiors;
                    }
                    start += child.count;
                    kept.push(child);
                }
                break;
            }
        }
        kept.extend(Self::leaves(scalars(start), pages)?);
        Self::from_leaves(&kept, pages)
    }

    fn leaves(
        scalars: impl Iterator<Item = MaterializedTextScalar>,
        pages: &mut HashMap<PageDigest, Vec<u8>>,
    ) -> Result<Vec<Child>, StorageError> {
        let mut leaves = Vec::new();
        let mut leaf: Vec<Scalar> = Vec::with_capacity(LEAF);
        let mut flush = |leaf: &mut Vec<Scalar>, leaves: &mut Vec<Child>| {
            if leaf.is_empty() {
                return Ok::<_, StorageError>(());
            }
            let count = leaf.len();
            leaves.push(Child {
                count,
                digest: put(pages, encode(&std::mem::take(leaf))?),
            });
            Ok(())
        };
        for scalar in scalars {
            leaf.push(Scalar::from(scalar));
            if leaf.len() == LEAF {
                flush(&mut leaf, &mut leaves)?;
            }
        }
        flush(&mut leaf, &mut leaves)?;
        Ok(leaves)
    }

    fn from_leaves(
        leaves: &[Child],
        pages: &mut HashMap<PageDigest, Vec<u8>>,
    ) -> Result<Self, StorageError> {
        let length = leaves.iter().map(|leaf| leaf.count).sum();
        let interiors = leaves
            .chunks(FANOUT)
            .map(|children| {
                Ok(Child {
                    count: children.iter().map(|child| child.count).sum(),
                    digest: put(pages, encode(&children)?),
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        Ok(Self { length, interiors })
    }

    /// Every page this root names, as digests, so a sweep can keep them.
    pub(crate) fn digests(&self, store: &dyn PageStore) -> Result<Vec<PageDigest>, StorageError> {
        let mut out = Vec::new();
        for interior in &self.interiors {
            out.push(named(&interior.digest)?);
            for child in fetch::<Vec<Child>>(store, &interior.digest)? {
                out.push(named(&child.digest)?);
            }
        }
        Ok(out)
    }

    pub(crate) fn length(&self) -> usize {
        self.length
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
            interior: None,
            leaf: Vec::new().into_iter(),
            next_interior: 0,
            next_leaf: 0,
            skip: start,
            failed: false,
        }
    }
}

fn put(pages: &mut HashMap<PageDigest, Vec<u8>>, bytes: Vec<u8>) -> String {
    let key = digest(&bytes);
    pages.insert(key, bytes);
    merge::bytes::hex(&key)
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

/// A walk over a projection's scalars from one rank: whole pages before the start are skipped by
/// their counts, never read.
pub(crate) struct TextPageReader<'a> {
    root: &'a TextRoot,
    store: &'a dyn PageStore,
    interior: Option<Vec<Child>>,
    leaf: std::vec::IntoIter<Scalar>,
    next_interior: usize,
    next_leaf: usize,
    skip: usize,
    failed: bool,
}

impl TextPageReader<'_> {
    fn advance(&mut self) -> Result<bool, StorageError> {
        loop {
            if let Some(children) = &self.interior {
                while let Some(child) = children.get(self.next_leaf) {
                    self.next_leaf += 1;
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
            }
            let Some(child) = self.root.interiors.get(self.next_interior) else {
                return Ok(false);
            };
            self.next_interior += 1;
            if self.skip >= child.count {
                self.skip -= child.count;
                continue;
            }
            self.interior = Some(fetch(self.store, &child.digest)?);
            self.next_leaf = 0;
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
