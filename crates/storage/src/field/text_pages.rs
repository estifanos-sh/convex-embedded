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

use merge::hash::{HashMap, HashSet};

use merge::engine::{MaterializedTextMark, MaterializedTextScalar};
use merge::protocol::CanonicalValue;
use merge::{OperationId, ScalarId};
use sha2::{Digest, Sha256};

use crate::error::StorageError;

/// The mean and the most scalars per leaf page, the mean chunks per interior page, and the most
/// one holds.
const LEAF: u64 = 128;
const LEAF_MOST: usize = 512;
const FANOUT: u128 = 32;
pub(super) const MOST: usize = 128;

pub(crate) type PageDigest = [u8; 32];

/// Where a projection's pages live. A durable store answers by digest; a missing page is `None`.
#[cfg_attr(
    not(feature = "testkit"),
    expect(
        unreachable_pub,
        reason = "reached from tests/ through the testkit feature"
    )
)]
pub trait PageStore {
    fn read(&self, digest: &PageDigest) -> Option<Vec<u8>>;

    /// The label of the chunk holding offset `offset` of insertion `insert`, and the ordinal of
    /// its leaf in that chunk, from the index the projection keeps beside its pages; `None` where
    /// it holds none.
    fn locate(&self, insert: &str, offset: u16) -> Option<(String, usize)> {
        let _ = (insert, offset);
        None
    }
}

/// What a build changed in the insertion index: the chunks rebuilt or dropped, whose index rows
/// go, and where each run of an insertion starts in a rebuilt chunk.
#[derive(Default)]
pub(crate) struct Located {
    pub(crate) rebuilt: Vec<String>,
    pub(crate) dropped: Vec<String>,
    /// Chunk label, insertion, first offset and leaf ordinal of every run start and leaf start.
    pub(crate) starts: Vec<(String, String, u16, usize)>,
    /// On an update, the superseded root's chunks in order: label, visible count, chunk page.
    pub(crate) previous: Vec<(String, usize, String)>,
}

#[cfg_attr(
    feature = "testkit",
    expect(
        clippy::implicit_hasher,
        reason = "the trait is public only to tests/, over this one map"
    )
)]
impl PageStore for HashMap<PageDigest, Vec<u8>> {
    fn read(&self, digest: &PageDigest) -> Option<Vec<u8>> {
        self.get(digest).cloned()
    }
}

struct Mark {
    key: String,
    operation: String,
    production: Option<String>,
    value: CanonicalValue,
}

/// Scalars one insertion wrote at consecutive offsets under the same marks, stored once.
pub(super) struct Run {
    insert: String,
    production: Option<String>,
    first: u16,
    text: String,
    marks: Vec<Mark>,
}

/// One child of the root or of a chunk entry: the scalars under it and its digest.
#[derive(Clone)]
struct Child {
    count: usize,
    digest: String,
    /// On an interior's child in the root: the label of its first chunk, so a point read finds
    /// the interior holding a chunk without reading the others.
    label: Option<String>,
}

/// One order chunk's scalars: its label, its visible count, and the chunk page listing the
/// leaves that hold them.
#[derive(Clone)]
struct Entry {
    label: String,
    /// The chunk's first scalar, which draws where its interior page ends.
    first: String,
    count: usize,
    digest: String,
}

/// The projection's root: its length and the interior pages under it, in order.
#[derive(Clone)]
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

/// The text a chunk page's leaves hold.
fn chunk_text(store: &dyn PageStore, digest: &str) -> Result<String, StorageError> {
    let mut text = String::new();
    for leaf in fetch::<Child>(store, digest)? {
        for run in fetch::<Run>(store, &leaf.digest)? {
            text.push_str(&run.text);
        }
    }
    Ok(text)
}

/// What an update of a text changed, as pairs of the text before and after: each run of chunks
/// it wrote or dropped between chunks it kept, widened by the kept text on either side up to the
/// nearest character that is not alphanumeric, so no word crosses a pair's edge. Runs whose kept
/// text between them is all alphanumeric are one pair. It reads the pages of the chunks the update
/// replaced and the engine's scalars of the rest, never the whole text; `None` when the chunks
/// kept are not in the order the superseded root held them.
pub(crate) fn changes(
    previous: &[(String, usize, String)],
    chunks: &[(u128, usize, bool)],
    store: &dyn PageStore,
    scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
) -> Result<Option<Vec<(String, String)>>, StorageError> {
    let held: HashMap<&str, (usize, usize)> = previous
        .iter()
        .enumerate()
        .map(|(at, (label, count, _))| (label.as_str(), (at, *count)))
        .collect();
    let mut starts = Vec::with_capacity(chunks.len());
    let mut start = 0;
    // Each new chunk's index among the old ones when the update kept it.
    let mut kept: Vec<Option<usize>> = Vec::with_capacity(chunks.len());
    let mut last = None;
    for (label, count, written) in chunks {
        starts.push(start);
        start += count;
        let old = held
            .get(format!("{label:032x}").as_str())
            .filter(|(_, held)| !written && held == count)
            .map(|(at, _)| *at);
        if let Some(at) = old {
            if last.is_some_and(|last| at <= last) {
                return Ok(None);
            }
            last = Some(at);
        }
        kept.push(old);
    }
    let text = |at: usize| -> String {
        scalars(starts[at], chunks[at].1)
            .into_iter()
            .map(|scalar| scalar.value)
            .collect()
    };
    // Runs of new chunks between kept ones, with the old chunks between the same kept neighbours.
    let mut runs: Vec<(usize, usize, usize, usize)> = Vec::new();
    let (mut new_from, mut old_from) = (0, 0);
    let ends = kept
        .iter()
        .copied()
        .chain(std::iter::once(Some(previous.len())));
    for (at, anchor) in ends.enumerate() {
        let Some(old_at) = anchor else { continue };
        if new_from < at || old_from < old_at {
            runs.push((new_from, at, old_from, old_at));
        }
        new_from = at + 1;
        old_from = old_at + 1;
    }
    let separated = |at: usize| text(at).chars().any(|c| !c.is_alphanumeric());
    let mut merged: Vec<(usize, usize, usize, usize)> = Vec::new();
    for run in runs {
        match merged.last_mut() {
            Some(last) if (last.1..run.0).all(|at| !separated(at)) => {
                last.1 = run.1;
                last.3 = run.3;
            }
            _ => merged.push(run),
        }
    }
    let mut out = Vec::with_capacity(merged.len());
    for (new_lo, new_hi, old_lo, old_hi) in merged {
        let (left, right) = context(&text, new_lo, new_hi, chunks.len());
        let mut before = left.clone();
        let mut held = (new_lo..new_hi)
            .filter_map(|at| kept[at].map(|old| (old, at)))
            .peekable();
        for (old, (_, _, digest)) in previous.iter().enumerate().take(old_hi).skip(old_lo) {
            match held.next_if(|(kept, _)| *kept == old) {
                Some((_, at)) => before.push_str(&text(at)),
                None => before.push_str(&chunk_text(store, digest)?),
            }
        }
        before.push_str(&right);
        let mut after = left;
        for at in new_lo..new_hi {
            after.push_str(&text(at));
        }
        after.push_str(&right);
        out.push((before, after));
    }
    Ok(Some(out))
}

/// The kept text either side of new chunks `new_lo..new_hi`, up to the nearest character that is
/// not alphanumeric (or the text's edge), read from `text` of each chunk.
fn context(
    text: &dyn Fn(usize) -> String,
    new_lo: usize,
    new_hi: usize,
    len: usize,
) -> (String, String) {
    let mut left = String::new();
    for at in (0..new_lo).rev() {
        let chunk = text(at);
        if let Some(cut) = chunk.rfind(|c: char| !c.is_alphanumeric()) {
            let width = chunk[cut..].chars().next().map_or(1, char::len_utf8);
            left.insert_str(0, &chunk[cut + width..]);
            break;
        }
        left.insert_str(0, &chunk);
    }
    let mut right = String::new();
    for at in new_hi..len {
        let chunk = text(at);
        if let Some(cut) = chunk.find(|c: char| !c.is_alphanumeric()) {
            right.push_str(&chunk[..cut]);
            break;
        }
        right.push_str(&chunk);
    }
    (left, right)
}

/// A page's bytes: its item count, then each item's fields, strings and counts length-prefixed.
pub(super) fn encode<T: Paged>(items: &[T]) -> Vec<u8> {
    let mut out = Out(Vec::new());
    out.count(items.len());
    for item in items {
        item.put(&mut out);
    }
    out.0
}

impl TextRoot {
    /// The root as its row stores it: hex of its length and its interiors, as a page is written.
    pub(crate) fn encode(&self) -> String {
        let mut out = Out(Vec::new());
        out.count(self.length);
        out.0.extend(encode(&self.interiors));
        merge::bytes::hex(&out.0)
    }

    /// The root a row stores, or `None` for text no root encodes.
    pub(crate) fn decode(text: &str) -> Option<Self> {
        let bytes = merge::bytes::decode_hex(text).ok()?;
        let mut input = In(&bytes);
        let length = input.count()?;
        let count = input.count()?;
        let mut interiors = Vec::with_capacity(count.min(bytes.len()));
        for _ in 0..count {
            interiors.push(Child::get(&mut input)?);
        }
        input.0.is_empty().then_some(Self { length, interiors })
    }
}

/// What a page is written into.
pub(super) struct Out(Vec<u8>);

impl Out {
    fn count(&mut self, value: usize) {
        self.0
            .extend_from_slice(&u64::try_from(value).unwrap_or(u64::MAX).to_le_bytes());
    }

    fn text(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    fn bytes(&mut self, value: &[u8]) {
        self.count(value.len());
        self.0.extend_from_slice(value);
    }

    fn maybe(&mut self, value: Option<&str>) {
        self.0.push(u8::from(value.is_some()));
        if let Some(value) = value {
            self.text(value);
        }
    }
}

/// What a page is read from; `None` is a page that does not decode.
pub(super) struct In<'b>(&'b [u8]);

impl In<'_> {
    fn count(&mut self) -> Option<usize> {
        let (head, rest) = self.0.split_first_chunk::<8>()?;
        self.0 = rest;
        usize::try_from(u64::from_le_bytes(*head)).ok()
    }

    fn bytes(&mut self) -> Option<&[u8]> {
        let width = self.count()?;
        let (field, rest) = self.0.split_at_checked(width)?;
        self.0 = rest;
        Some(field)
    }

    fn text(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }

    /// Reads an optional text into `into`; `None` when the page does not decode.
    fn maybe(&mut self, into: &mut Option<String>) -> Option<()> {
        let (flag, rest) = self.0.split_first()?;
        self.0 = rest;
        *into = if *flag == 0 { None } else { Some(self.text()?) };
        Some(())
    }
}

/// One item of a page.
pub(super) trait Paged: Sized {
    fn put(&self, out: &mut Out);
    fn get(input: &mut In<'_>) -> Option<Self>;
}

impl Paged for Run {
    fn put(&self, out: &mut Out) {
        out.text(&self.insert);
        out.maybe(self.production.as_deref());
        out.count(usize::from(self.first));
        out.text(&self.text);
        out.count(self.marks.len());
        for mark in &self.marks {
            out.text(&mark.key);
            out.text(&mark.operation);
            out.maybe(mark.production.as_deref());
            out.bytes(&super::items::Canonical::encode(&mark.value));
        }
    }

    fn get(input: &mut In<'_>) -> Option<Self> {
        let insert = input.text()?;
        let mut production = None;
        input.maybe(&mut production)?;
        let first = u16::try_from(input.count()?).ok()?;
        let text = input.text()?;
        let count = input.count()?;
        let mut marks = Vec::with_capacity(count.min(input.0.len()));
        for _ in 0..count {
            let key = input.text()?;
            let operation = input.text()?;
            let mut production = None;
            input.maybe(&mut production)?;
            marks.push(Mark {
                key,
                operation,
                production,
                value: super::items::Canonical::decode(input.bytes()?).ok()?,
            });
        }
        Some(Self {
            insert,
            production,
            first,
            text,
            marks,
        })
    }
}

impl Paged for Child {
    fn put(&self, out: &mut Out) {
        out.count(self.count);
        out.text(&self.digest);
        out.maybe(self.label.as_deref());
    }

    fn get(input: &mut In<'_>) -> Option<Self> {
        let count = input.count()?;
        let digest = input.text()?;
        let mut label = None;
        input.maybe(&mut label)?;
        Some(Self {
            count,
            digest,
            label,
        })
    }
}

impl Paged for Entry {
    fn put(&self, out: &mut Out) {
        out.text(&self.label);
        out.text(&self.first);
        out.count(self.count);
        out.text(&self.digest);
    }

    fn get(input: &mut In<'_>) -> Option<Self> {
        Some(Self {
            label: input.text()?,
            first: input.text()?,
            count: input.count()?,
            digest: input.text()?,
        })
    }
}

fn corrupt(reason: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("text projection refused: {reason}"))
}

/// Whether an interior page ends after the chunk that starts at scalar `first`: drawn from the
/// chunk's content, not its order label, so neither an edit elsewhere nor a relabel moves any
/// other group.
fn boundary(first: &str) -> bool {
    let hash = Sha256::new()
        .chain_update(b"text-projection/interior")
        .chain_update(first.as_bytes())
        .finalize();
    u128::from(hash[0]) < 256 / FANOUT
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
        located: &mut Located,
    ) -> Result<Self, StorageError> {
        let chunks = chunks
            .iter()
            .map(|(label, count)| (*label, *count, true))
            .collect::<Vec<_>>();
        Self::assemble(
            &chunks,
            &HashMap::default(),
            &HashMap::<PageDigest, Vec<u8>>::default(),
            scalars,
            &mut Pages { written: pages },
            located,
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
        located: &mut Located,
    ) -> Result<Self, StorageError> {
        let mut held = HashMap::default();
        for interior in &previous.interiors {
            for entry in fetch::<Entry>(store, &interior.digest)? {
                located
                    .previous
                    .push((entry.label.clone(), entry.count, entry.digest.clone()));
                held.insert(entry.label.clone(), entry);
            }
        }
        let root = Self::assemble(
            chunks,
            &held,
            store,
            scalars,
            &mut Pages { written: pages },
            located,
        )?;
        let current = chunks
            .iter()
            .map(|(label, _, _)| format!("{label:032x}"))
            .collect::<merge::hash::HashSet<_>>();
        located
            .dropped
            .extend(held.into_keys().filter(|label| !current.contains(label)));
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
        located: &mut Located,
    ) -> Result<Self, StorageError> {
        let mut entries = Vec::with_capacity(chunks.len());
        let mut start = 0;
        for (label, count, written) in chunks {
            let name = format!("{label:032x}");
            let entry = match held.get(&name) {
                Some(entry) if !written && entry.count == *count => entry.clone(),
                previous => Self::rebuild(
                    name,
                    *count,
                    scalars(start, *count),
                    previous,
                    store,
                    pages,
                    located,
                )?,
            };
            start += count;
            entries.push(entry);
        }
        let interiors = Self::group(entries, pages)?;
        Ok(Self {
            length: start,
            interiors,
        })
    }

    /// Writes one chunk's leaves and chunk page, recording its run starts in `located`.
    fn rebuild(
        name: String,
        count: usize,
        scalars: Vec<MaterializedTextScalar>,
        previous: Option<&Entry>,
        store: &dyn PageStore,
        pages: &mut Pages<'_>,
        located: &mut Located,
    ) -> Result<Entry, StorageError> {
        let mut leaves = Vec::new();
        let mut first = String::new();
        let mut leaf: Vec<MaterializedTextScalar> = Vec::new();
        let flush = |leaf: &mut Vec<MaterializedTextScalar>,
                     leaves: &mut Vec<Child>,
                     pages: &mut Pages<'_>|
         -> Result<(), StorageError> {
            if !leaf.is_empty() {
                let count = leaf.len();
                leaves.push(Child {
                    count,
                    digest: pages.put(encode(&runs(&std::mem::take(leaf))?)),
                    label: None,
                });
            }
            Ok(())
        };
        located.rebuilt.push(name.clone());
        let mut previous_scalar: Option<(String, u16)> = None;
        for scalar in scalars {
            if first.is_empty() {
                first.clone_from(&scalar.scalar_id);
            }
            if let Some((insert, offset)) = scalar
                .scalar_id
                .rsplit_once('/')
                .and_then(|(insert, offset)| Some((insert, offset.parse::<u16>().ok()?)))
            {
                let continues = !leaf.is_empty()
                    && previous_scalar.as_ref().is_some_and(|(held, at)| {
                        held == insert && at.checked_add(1) == Some(offset)
                    });
                if !continues {
                    located
                        .starts
                        .push((name.clone(), insert.to_owned(), offset, leaves.len()));
                }
                previous_scalar = Some((insert.to_owned(), offset));
            }
            let ends = leaf_boundary(&scalar.scalar_id);
            leaf.push(scalar);
            if ends || leaf.len() == LEAF_MOST {
                flush(&mut leaf, &mut leaves, pages)?;
            }
        }
        flush(&mut leaf, &mut leaves, pages)?;
        let digest = pages.put(encode(&leaves));
        if let Some(previous) = previous {
            Self::keep_held(store, previous, &digest, &leaves, pages);
        }
        Ok(Entry {
            digest,
            label: name,
            first,
            count,
        })
    }

    /// A leaf, or a chunk page, this chunk already held is stored; only the pages it did not are
    /// new.
    fn keep_held(
        store: &dyn PageStore,
        previous: &Entry,
        digest: &str,
        leaves: &[Child],
        pages: &mut Pages<'_>,
    ) {
        let held: Vec<Child> = fetch(store, &previous.digest).unwrap_or_default();
        for page in held
            .iter()
            .map(|leaf| &leaf.digest)
            .chain([&previous.digest])
            .filter(|held| *held == digest || leaves.iter().any(|leaf| leaf.digest == **held))
        {
            if let Ok(page) = named(page) {
                pages.written.remove(&page);
            }
        }
    }

    /// Groups chunk entries into interior pages at content-defined boundaries.
    fn group(entries: Vec<Entry>, pages: &mut Pages<'_>) -> Result<Vec<Child>, StorageError> {
        let mut interiors = Vec::new();
        let mut group: Vec<Entry> = Vec::new();
        let flush = |group: &mut Vec<Entry>, interiors: &mut Vec<Child>, pages: &mut Pages<'_>| {
            if group.is_empty() {
                return Ok::<_, StorageError>(());
            }
            interiors.push(Child {
                count: group.iter().map(|entry| entry.count).sum(),
                label: group.first().map(|entry| entry.label.clone()),
                digest: pages.put(encode(&std::mem::take(group))),
            });
            Ok(())
        };
        for entry in entries {
            let ends = boundary(&entry.first);
            group.push(entry);
            if ends || group.len() == MOST {
                flush(&mut group, &mut interiors, pages)?;
            }
        }
        flush(&mut group, &mut interiors, pages)?;
        Ok(interiors)
    }

    pub(crate) fn length(&self) -> usize {
        self.length
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn interior_count(&self) -> usize {
        self.interiors.len()
    }

    /// The shown scalar `id` (`insert/offset`), found through the insertion index and the one
    /// chunk holding it, or `None` when the text shows no such scalar.
    pub(crate) fn scalar(
        &self,
        store: &dyn PageStore,
        id: &str,
    ) -> Result<Option<MaterializedTextScalar>, StorageError> {
        let Some((insert, offset)) = id
            .rsplit_once('/')
            .and_then(|(insert, offset)| Some((insert, offset.parse::<u16>().ok()?)))
        else {
            return Ok(None);
        };
        let Some((label, leaf)) = store.locate(insert, offset) else {
            return Ok(None);
        };
        let at = self.interiors.partition_point(|interior| {
            interior.label.as_ref().is_some_and(|first| *first <= label)
        });
        let Some(interior) = at.checked_sub(1).and_then(|at| self.interiors.get(at)) else {
            return Ok(None);
        };
        let Some(entry) = fetch::<Entry>(store, &interior.digest)?
            .into_iter()
            .find(|entry| entry.label == label)
        else {
            return Ok(None);
        };
        let Some(leaf) = fetch::<Child>(store, &entry.digest)?.into_iter().nth(leaf) else {
            return Ok(None);
        };
        Ok(expand(fetch(store, &leaf.digest)?)?
            .into_iter()
            .find(|scalar| scalar.scalar_id == id))
    }

    /// The pages `previous` names that this root does not, found by walking only the subtrees
    /// whose digests changed: an update releases the pages it rewrote, never the whole text.
    /// `old` answers `previous`'s pages and `new` this root's.
    pub(crate) fn released(
        &self,
        previous: &Self,
        old: &dyn PageStore,
        new: &dyn PageStore,
    ) -> Result<Vec<PageDigest>, StorageError> {
        let changed = |from: &Self, to: &Self| -> Vec<String> {
            let kept: HashSet<&str> = to
                .interiors
                .iter()
                .map(|child| child.digest.as_str())
                .collect();
            from.interiors
                .iter()
                .filter(|child| !kept.contains(child.digest.as_str()))
                .map(|child| child.digest.clone())
                .collect()
        };
        let mut entries = HashSet::default();
        let mut leaves = HashSet::default();
        for interior in changed(self, previous) {
            for entry in fetch::<Entry>(new, &interior)? {
                for leaf in fetch::<Child>(new, &entry.digest)? {
                    leaves.insert(leaf.digest);
                }
                entries.insert(entry.digest);
            }
        }
        let mut released = Vec::new();
        for interior in changed(previous, self) {
            released.push(named(&interior)?);
            for entry in fetch::<Entry>(old, &interior)? {
                if entries.contains(&entry.digest) {
                    continue;
                }
                released.push(named(&entry.digest)?);
                for leaf in fetch::<Child>(old, &entry.digest)? {
                    if !leaves.contains(&leaf.digest) {
                        released.push(named(&leaf.digest)?);
                    }
                }
            }
        }
        Ok(released)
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

fn fetch<T: Paged>(store: &dyn PageStore, named: &str) -> Result<Vec<T>, StorageError> {
    let expected = self::named(named)?;
    let bytes = store
        .read(&expected)
        .ok_or_else(|| corrupt("a named page is missing"))?;
    if digest(&bytes) != expected {
        return Err(corrupt(
            "a page does not hash to the digest its parent names",
        ));
    }
    let mut input = In(&bytes);
    let items = (|| {
        let count = input.count()?;
        let mut items = Vec::with_capacity(count.min(bytes.len()));
        for _ in 0..count {
            items.push(T::get(&mut input)?);
        }
        input.0.is_empty().then_some(items)
    })();
    items.ok_or_else(|| corrupt("a page does not decode"))
}

/// A walk over a projection's scalars from one rank: whole interiors, chunks and leaves before
/// the start are skipped by their counts, never read.
pub(crate) struct TextPageReader<'a> {
    root: &'a TextRoot,
    store: &'a dyn PageStore,
    entries: std::vec::IntoIter<Entry>,
    leaves: std::vec::IntoIter<Child>,
    leaf: std::vec::IntoIter<MaterializedTextScalar>,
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
                let mut scalars = expand(fetch(self.store, &child.digest)?)?;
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
                self.leaves = fetch::<Child>(self.store, &entry.digest)?.into_iter();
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
            self.entries = fetch::<Entry>(self.store, &child.digest)?.into_iter();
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
                return Some(Ok(scalar));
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

fn mark(mark: &MaterializedTextMark) -> Mark {
    Mark {
        key: mark.key.clone(),
        operation: mark.operation_id.clone(),
        production: mark
            .production_operation_id
            .map(|id| merge::bytes::hex(id.as_bytes())),
        value: mark.value.clone(),
    }
}

/// A leaf's scalars as the runs they form: an insertion's consecutive offsets, under the same
/// marks, share one run.
pub(super) fn runs(scalars: &[MaterializedTextScalar]) -> Result<Vec<Run>, StorageError> {
    let mut runs: Vec<Run> = Vec::new();
    let mut last: Option<&MaterializedTextScalar> = None;
    for scalar in scalars {
        let (insert, offset) = scalar
            .scalar_id
            .rsplit_once('/')
            .and_then(|(insert, offset)| Some((insert, offset.parse::<u16>().ok()?)))
            .ok_or_else(|| corrupt("a scalar identity has no offset"))?;
        let continues = last.is_some_and(|previous| {
            previous.marks == scalar.marks
                && previous.scalar_id.rsplit_once('/').is_some_and(
                    |(previous_insert, previous_offset)| {
                        previous_insert == insert
                            && previous_offset
                                .parse::<u16>()
                                .ok()
                                .and_then(|offset| offset.checked_add(1))
                                == Some(offset)
                    },
                )
                && match (previous.production_scalar_id, scalar.production_scalar_id) {
                    (Some(previous), Some(current)) => {
                        previous.operation_id == current.operation_id
                            && previous.scalar_offset.checked_add(1) == Some(current.scalar_offset)
                            && current.scalar_offset == offset
                    }
                    (None, None) => true,
                    _ => false,
                }
        });
        match runs.last_mut() {
            Some(run) if continues => run.text.push(scalar.value),
            _ => {
                if scalar
                    .production_scalar_id
                    .is_some_and(|id| id.scalar_offset != offset)
                {
                    return Err(corrupt("a scalar's production offset is not its offset"));
                }
                runs.push(Run {
                    insert: insert.to_owned(),
                    production: scalar
                        .production_scalar_id
                        .map(|id| merge::bytes::hex(id.operation_id.as_bytes())),
                    first: offset,
                    text: scalar.value.to_string(),
                    marks: scalar.marks.iter().map(mark).collect(),
                });
            }
        }
        last = Some(scalar);
    }
    Ok(runs)
}

/// The scalars a leaf's runs hold.
fn expand(runs: Vec<Run>) -> Result<Vec<MaterializedTextScalar>, StorageError> {
    let operation = |text: &str| -> Result<OperationId, StorageError> {
        OperationId::try_from(unhex(text)?.as_slice())
            .map_err(|_| corrupt("a page names a malformed operation"))
    };
    let mut scalars = Vec::new();
    for run in runs {
        let production = run.production.as_deref().map(operation).transpose()?;
        let marks = run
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
            .collect::<Result<Vec<_>, StorageError>>()?;
        for (at, value) in run.text.chars().enumerate() {
            let offset = u16::try_from(at)
                .ok()
                .and_then(|at| run.first.checked_add(at))
                .ok_or_else(|| corrupt("a run outgrows its insertion"))?;
            scalars.push(MaterializedTextScalar {
                scalar_id: format!("{}/{offset}", run.insert),
                production_scalar_id: production.map(|operation_id| ScalarId {
                    operation_id,
                    scalar_offset: offset,
                }),
                value,
                marks: marks.clone(),
            });
        }
    }
    Ok(scalars)
}
