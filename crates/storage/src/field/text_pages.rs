//! A text container's rendered scalars as content-addressed pages: the device's paged, persistent
//! projection of one text field.
//!
//! The projection is derived. It is built from the engine that canonical history hydrates, and
//! each page enters the store, which only the device's own build writes, named by its digest: a
//! page is verified on entry, and the store's checksums hold it after, so a read finds pages by
//! the digests its root names and never hashes them again.
//!
//! Leaves follow the text order's chunks: each chunk's visible scalars are one or more leaves
//! under the chunk's page. Above the chunks the pages form a tree whose every level groups the
//! level below at boundaries drawn from each item's first scalar, never its position, so the tree
//! is a function of the chunks alone: an edit that writes one chunk rewrites that chunk's leaves
//! and the path of nodes above it, and the grouping of every other chunk stays where it was. The
//! root lists the top level's nodes. A read from rank `start` walks root → nodes → chunk → leaf,
//! skipping whole nodes, chunks and leaves by their counts.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use merge::hash::{HashMap, HashSet};

use crate::keyspace::search::TERM_BYTES;

use merge::engine::{MaterializedTextScalar, TextProjectionChanges};
use merge::protocol::CanonicalValue;

use sha2::{Digest, Sha256};

use crate::error::StorageError;

/// The mean and the most scalars per leaf page, the mean items per node page, the most one holds,
/// and the most nodes the root lists before the tree grows a level.
const LEAF: u64 = 128;
const LEAF_MOST: usize = 512;
const FANOUT: u128 = 32;
pub(super) const MOST: usize = 128;
const ROOT_MOST: usize = 32;

pub(crate) type PageDigest = [u8; 32];

/// A text order chunk's label, which orders the chunks.
type Label = u128;

/// A scalar's identity as a page names it: its insertion's operation and its offset there.
type First = [u8; merge::SCALAR_BYTES];

/// The identity a scalar `id` is named by.
fn first_of(id: &merge::ScalarId) -> First {
    let mut first = [0; merge::SCALAR_BYTES];
    first[..merge::OPERATION_BYTES].copy_from_slice(id.operation_id.as_bytes());
    first[merge::OPERATION_BYTES..].copy_from_slice(&id.scalar_offset.to_be_bytes());
    first
}

/// What a window of chunks holds at one place: a chunk, or the kept text between two stretches
/// joined as one, which starts at the rank it names.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Chunk(Label),
    Between(usize),
}

/// Where a projection's pages live. A durable store answers by digest; a missing page is `None`.
pub(crate) trait PageStore {
    fn read(&self, digest: &PageDigest) -> Result<Option<Rc<[u8]>>, StorageError>;

    /// The page `digest` names, copied into `out`, whose allocation a walk of many pages reuses;
    /// answers whether the page is held.
    fn read_into(&self, digest: &PageDigest, out: &mut Vec<u8>) -> Result<bool, StorageError> {
        let Some(page) = self.read(digest)? else {
            return Ok(false);
        };
        out.clear();
        out.extend_from_slice(&page);
        Ok(true)
    }
}

/// What a build changed in the insertion index: the chunks rebuilt or dropped, whose index rows
/// go, and where each run of an insertion starts in a rebuilt chunk.
#[derive(Default)]
pub(crate) struct Located {
    /// On an update, each stretch of chunks it regrouped: what a search index rereads.
    pub(crate) windows: Vec<Window>,
    /// On an update, the pages the superseded root named and this one does not.
    pub(crate) released: Vec<PageDigest>,
    /// Whether the text was built whole, every chunk written and every word to read again.
    pub(crate) whole: bool,
}

/// One stretch of chunks an update regrouped: the superseded chunks there (label, visible count,
/// chunk page), the chunks now there (label, visible count, whether rebuilt), and the rank the
/// stretch now starts at.
#[derive(Clone)]
pub(crate) struct Window {
    previous: Vec<(Slot, usize, Option<PageDigest>)>,
    current: Vec<(Slot, usize, bool)>,
    start: usize,
}

impl PageStore for HashMap<PageDigest, Vec<u8>> {
    fn read(&self, digest: &PageDigest) -> Result<Option<Rc<[u8]>>, StorageError> {
        Ok(self.get(digest).map(|page| Rc::from(page.as_slice())))
    }
}

struct Mark {
    key: String,
    value: CanonicalValue,
}

/// What a walk of a text's runs hands each one: its text and its marks.
type RunVisit<'v> = dyn FnMut(&str, &[Mark]) -> Result<(), StorageError> + 'v;

/// Scalars one insertion wrote at consecutive offsets under the same marks, stored once: its
/// insertion, its first offset there, its text and its marks. A leaf page lists them.
struct Run;

/// One leaf of a chunk page: the scalars it holds and its digest.
#[derive(Clone)]
struct Leaf {
    count: usize,
    digest: PageDigest,
}

/// One order chunk's scalars: its label, its visible count, and the chunk page listing the
/// leaves that hold them.
#[derive(Clone)]
struct Entry {
    label: Label,
    /// The chunk's first scalar, which draws where the node above it ends.
    first: First,
    count: usize,
    digest: PageDigest,
}

/// A node above the chunks: its page lists the entries of the chunks under it (a node of level
/// one) or the nodes of the level below. It carries the scalars under it, how many items its page
/// lists, and its first chunk's label and first scalar, which place it and draw where its own
/// parent ends.
#[derive(Clone)]
struct Node {
    count: usize,
    items: usize,
    label: Label,
    first: First,
    digest: PageDigest,
}

/// An item a node's page lists: a chunk entry, or a node of the level below.
trait Item: Paged + Clone {
    fn label(&self) -> Label;
    fn first(&self) -> &First;
    fn count(&self) -> usize;
    fn digest(&self) -> &PageDigest;
}

impl Item for Entry {
    fn label(&self) -> Label {
        self.label
    }

    fn first(&self) -> &First {
        &self.first
    }

    fn count(&self) -> usize {
        self.count
    }

    fn digest(&self) -> &PageDigest {
        &self.digest
    }
}

impl Item for Node {
    fn label(&self) -> Label {
        self.label
    }

    fn first(&self) -> &First {
        &self.first
    }

    fn count(&self) -> usize {
        self.count
    }

    fn digest(&self) -> &PageDigest {
        &self.digest
    }
}

/// The projection's root: its length, its height (the level of the nodes it lists, one at least),
/// and those nodes in order.
#[derive(Clone)]
pub(crate) struct TextRoot {
    length: usize,
    height: usize,
    nodes: Vec<Node>,
}

fn digest(bytes: &[u8]) -> PageDigest {
    Sha256::new()
        .chain_update(b"text-projection/page")
        .chain_update(bytes)
        .finalize()
        .into()
}

/// The text a chunk page's leaves hold; a window's kept text between stretches names none.
fn chunk_text(store: &dyn PageStore, digest: Option<&PageDigest>) -> Result<String, StorageError> {
    let digest = digest.ok_or_else(|| corrupt("a window rereads text no chunk holds"))?;
    let mut text = String::new();
    for leaf in fetch::<Leaf>(store, digest)? {
        let mut bytes = Vec::new();
        page(store, &leaf.digest, &mut bytes)?;
        Run::visit_in(&bytes, &mut |run, _| {
            text.push_str(run);
            Ok(())
        })?;
    }
    Ok(text)
}

/// What an update of a text changed, as pairs of the text before and after: each run of chunks
/// it wrote or dropped between chunks it kept, widened by the kept text on either side up to the
/// nearest character that is not alphanumeric, so no word crosses a pair's edge. Runs whose kept
/// text between them is all alphanumeric are one pair. The stretches the update regrouped are read
/// as one, the text between them kept, so a word's context never ends at a stretch's edge; kept
/// text is read only where a changed word's context reaches it. It reads the pages of the chunks
/// the update replaced and the engine's scalars near the rest, never the whole text.
pub(crate) fn changes(
    windows: &[Window],
    store: &dyn PageStore,
    scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
) -> Result<Vec<(String, String)>, StorageError> {
    let Some((first, rest)) = windows.split_first() else {
        return Ok(Vec::new());
    };
    let mut joined = first.clone();
    for window in rest {
        joined.join(window);
    }
    joined.changes(store, scalars)
}

impl Window {
    fn end(&self) -> usize {
        self.start
            + self
                .current
                .iter()
                .map(|(_, count, _)| count)
                .sum::<usize>()
    }

    /// `next`, which starts after this one, joined to this window as one: the text between is a
    /// chunk both sides keep.
    fn join(&mut self, next: &Self) {
        let gap = next.start.saturating_sub(self.end());
        let slot = Slot::Between(self.end());
        self.previous.push((slot, gap, None));
        self.current.push((slot, gap, false));
        self.previous.extend(next.previous.iter().copied());
        self.current.extend(next.current.iter().copied());
    }

    fn changes(
        &self,
        store: &dyn PageStore,
        scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let previous = &self.previous;
        let chunks = &self.current;
        let held: HashMap<Slot, (usize, usize)> = previous
            .iter()
            .enumerate()
            .map(|(at, (slot, count, _))| (*slot, (at, *count)))
            .collect();
        let mut starts = Vec::with_capacity(chunks.len() + 1);
        let mut start = self.start;
        // Each new chunk's index among the old ones when the update kept it.
        let mut kept: Vec<Option<usize>> = Vec::with_capacity(chunks.len());
        let mut last = None;
        for (slot, count, written) in chunks {
            starts.push(start);
            start += count;
            let old = held
                .get(slot)
                .filter(|(_, held)| !written && held == count)
                .map(|(at, _)| *at);
            if let Some(at) = old {
                if last.is_some_and(|last| at <= last) {
                    return Err(StorageError::Invariant(
                        "an update kept text chunks out of their order".to_owned(),
                    ));
                }
                last = Some(at);
            }
            kept.push(old);
        }
        starts.push(start);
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
        // Whether the kept chunks `gap` part two runs' words, read a block at a time up to the
        // first character that is not alphanumeric: a kept gap may be the whole text between two
        // regrouped stretches. Past a term's bytes of letters it parts them too, since a token
        // that long is dropped from the index (`RemoveLongFilter`, `keyspace::search`), so no
        // word the index holds spans the gap.
        let separated = |gap: std::ops::Range<usize>| {
            let mut bytes = 0;
            for at in gap {
                let (from, to) = (starts[at], starts[at + 1]);
                for block in (from..to).step_by(64) {
                    for scalar in scalars(block, (to - block).min(64)) {
                        if !scalar.value.is_alphanumeric() {
                            return true;
                        }
                        bytes += scalar.value.len_utf8();
                        if bytes >= TERM_BYTES {
                            return true;
                        }
                    }
                }
            }
            false
        };
        let mut merged: Vec<(usize, usize, usize, usize)> = Vec::new();
        for run in runs {
            match merged.last_mut() {
                Some(last) if !separated(last.1..run.0) => {
                    last.1 = run.1;
                    last.3 = run.3;
                }
                _ => merged.push(run),
            }
        }
        let mut out = Vec::with_capacity(merged.len());
        for (new_lo, new_hi, old_lo, old_hi) in merged {
            let left = left_context(scalars, starts[new_lo]);
            let right = right_context(scalars, starts[new_hi]);
            let mut before = left.clone();
            let mut held = (new_lo..new_hi)
                .filter_map(|at| kept[at].map(|old| (old, at)))
                .peekable();
            for (old, (_, _, digest)) in previous.iter().enumerate().take(old_hi).skip(old_lo) {
                match held.next_if(|(kept, _)| *kept == old) {
                    Some((_, at)) => before.push_str(&text(at)),
                    None => before.push_str(&chunk_text(store, digest.as_ref())?),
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
        Ok(out)
    }
}

/// The kept text before rank `at` back to the nearest character that is not alphanumeric, or the
/// text's start. A word as long as a term can be is dropped from the index whatever its length,
/// so a context of that many alphanumeric characters stands for any longer one.
fn left_context(
    scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
    at: usize,
) -> String {
    let from = at.saturating_sub(TERM_BYTES);
    let block = scalars(from, at - from);
    let word = block
        .iter()
        .rev()
        .take_while(|scalar| scalar.value.is_alphanumeric())
        .count();
    block[block.len() - word..]
        .iter()
        .map(|scalar| scalar.value)
        .collect()
}

/// The kept text from rank `at` on to the nearest character that is not alphanumeric, or the
/// text's end, as far as a term can reach.
fn right_context(
    scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
    at: usize,
) -> String {
    scalars(at, TERM_BYTES)
        .into_iter()
        .map(|scalar| scalar.value)
        .take_while(|c| c.is_alphanumeric())
        .collect()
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

    /// A field every page of its kind writes at one width, so it needs no length.
    fn fixed(&mut self, value: &[u8]) {
        self.0.extend_from_slice(value);
    }
}

/// What a page is read from; `None` is a page that does not decode.
pub(super) struct In<'b>(&'b [u8]);

impl<'b> In<'b> {
    fn count(&mut self) -> Option<usize> {
        let (head, rest) = self.0.split_first_chunk::<8>()?;
        self.0 = rest;
        usize::try_from(u64::from_le_bytes(*head)).ok()
    }

    fn bytes(&mut self) -> Option<&'b [u8]> {
        let width = self.count()?;
        let (field, rest) = self.0.split_at_checked(width)?;
        self.0 = rest;
        Some(field)
    }

    fn text(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }

    fn str(&mut self) -> Option<&'b str> {
        std::str::from_utf8(self.bytes()?).ok()
    }

    fn fixed<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (field, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*field)
    }
}

/// One item of a page.
pub(super) trait Paged: Sized {
    fn put(&self, out: &mut Out);
    fn get(input: &mut In<'_>) -> Option<Self>;
}

impl Run {
    /// Hands each run of a leaf page to `visit` as its text and marks, read in place.
    fn visit_in(bytes: &[u8], visit: &mut RunVisit<'_>) -> Result<(), StorageError> {
        let undecoded = || corrupt("a page does not decode");
        let mut input = In(bytes);
        let count = input.count().ok_or_else(undecoded)?;
        let mut marks = Vec::new();
        for _ in 0..count {
            let text = (|| {
                input.fixed::<{ merge::OPERATION_BYTES }>()?;
                u16::try_from(input.count()?).ok()?;
                let text = input.str()?;
                marks.clear();
                for _ in 0..input.count()? {
                    let key = input.text()?;
                    input.fixed::<{ merge::OPERATION_BYTES }>()?;
                    marks.push(Mark {
                        key,
                        value: super::canonical::Canonical::decode(input.bytes()?).ok()?,
                    });
                }
                Some(text)
            })()
            .ok_or_else(undecoded)?;
            visit(text, &marks)?;
        }
        if input.0.is_empty() {
            Ok(())
        } else {
            Err(undecoded())
        }
    }
}

impl Leaf {
    fn digest_in(input: &mut In<'_>) -> Option<PageDigest> {
        input.count()?;
        input.fixed()
    }
}

impl Node {
    fn digest_in(input: &mut In<'_>) -> Option<PageDigest> {
        input.count()?;
        input.count()?;
        input.fixed::<16>()?;
        input.fixed::<{ merge::SCALAR_BYTES }>()?;
        input.fixed()
    }
}

impl Entry {
    fn digest_in(input: &mut In<'_>) -> Option<PageDigest> {
        input.fixed::<16>()?;
        input.fixed::<{ merge::SCALAR_BYTES }>()?;
        input.count()?;
        input.fixed()
    }
}

impl Paged for Leaf {
    fn put(&self, out: &mut Out) {
        out.count(self.count);
        out.fixed(&self.digest);
    }

    fn get(input: &mut In<'_>) -> Option<Self> {
        Some(Self {
            count: input.count()?,
            digest: input.fixed()?,
        })
    }
}

impl Paged for Node {
    fn put(&self, out: &mut Out) {
        out.count(self.count);
        out.count(self.items);
        out.fixed(&self.label.to_be_bytes());
        out.fixed(&self.first);
        out.fixed(&self.digest);
    }

    fn get(input: &mut In<'_>) -> Option<Self> {
        Some(Self {
            count: input.count()?,
            items: input.count()?,
            label: Label::from_be_bytes(input.fixed()?),
            first: input.fixed()?,
            digest: input.fixed()?,
        })
    }
}

impl Paged for Entry {
    fn put(&self, out: &mut Out) {
        out.fixed(&self.label.to_be_bytes());
        out.fixed(&self.first);
        out.count(self.count);
        out.fixed(&self.digest);
    }

    fn get(input: &mut In<'_>) -> Option<Self> {
        Some(Self {
            label: Label::from_be_bytes(input.fixed()?),
            first: input.fixed()?,
            count: input.count()?,
            digest: input.fixed()?,
        })
    }
}

#[cold]
#[inline(never)]
fn corrupt(reason: &str) -> StorageError {
    StorageError::Invariant(format!("text projection refused: {reason}"))
}

/// Whether a node of `level` ends after the item whose first scalar is `first`: drawn from that
/// scalar's identity, not its position or order label, so neither an edit elsewhere nor a relabel
/// moves any other group, and each level draws apart from the one below.
fn boundary(level: usize, first: &First) -> bool {
    let hash = Sha256::new()
        .chain_update(b"text-projection/node")
        .chain_update(u64::try_from(level).unwrap_or(u64::MAX).to_le_bytes())
        .chain_update(first)
        .finalize();
    u128::from(hash[0]) < 256 / FANOUT
}

/// Whether a leaf ends after the scalar `id`: drawn from the identity alone, so an insertion
/// inside a chunk rewrites the leaf it lands in and the leaves after it keep their digests.
fn leaf_boundary(id: &merge::ScalarId) -> bool {
    let hash = Sha256::digest(first_of(id));
    u64::from_be_bytes(hash[..8].try_into().unwrap_or_default()) % LEAF == 0
}

/// Pages written while building, and the digests a build must not count as new.
pub(crate) struct Pages<'a> {
    pub(crate) written: &'a mut HashMap<PageDigest, Vec<u8>>,
}

impl Pages<'_> {
    fn put(&mut self, bytes: Vec<u8>) -> PageDigest {
        let key = digest(&bytes);
        self.written.insert(key, bytes);
        key
    }

    /// A page the store already holds is not written again.
    fn held(&mut self, digest: &PageDigest) {
        self.written.remove(digest);
    }
}

/// The superseded tree's pages as one update reads them: each read once, however many walks pass
/// it.
struct Memo<'a> {
    store: &'a dyn PageStore,
    read: RefCell<HashMap<PageDigest, Option<Rc<[u8]>>>>,
}

impl PageStore for Memo<'_> {
    fn read(&self, digest: &PageDigest) -> Result<Option<Rc<[u8]>>, StorageError> {
        if let Some(page) = self.read.borrow().get(digest) {
            return Ok(page.clone());
        }
        let page = self.store.read(digest)?;
        self.read.borrow_mut().insert(*digest, page.clone());
        Ok(page)
    }
}

/// A place on one level of the superseded tree: the node lists from the root's down to that
/// level, where the place stands in each, and the rank each list starts at.
#[derive(Clone)]
struct Path {
    lists: Vec<(Vec<Node>, usize, usize)>,
}

impl Path {
    fn current(&self) -> &Node {
        let (list, at, _) = self.lists.last().expect("a path holds a list");
        &list[*at]
    }

    /// The rank the current node starts at.
    fn rank(&self) -> usize {
        let (list, at, base) = self.lists.last().expect("a path holds a list");
        base + list[..*at].iter().map(|node| node.count).sum::<usize>()
    }

    /// Whether no node of this level comes before the current one.
    fn first(&self) -> bool {
        self.lists.iter().all(|(_, at, _)| *at == 0)
    }

    /// Steps to the next node of this level; false past the level's last.
    fn advance(&mut self, store: &dyn PageStore) -> Result<bool, StorageError> {
        let mut depth = self.lists.len();
        loop {
            let Some((list, at, _)) = depth.checked_sub(1).and_then(|at| self.lists.get_mut(at))
            else {
                return Ok(false);
            };
            if *at + 1 < list.len() {
                *at += 1;
                break;
            }
            depth -= 1;
        }
        for below in depth..self.lists.len() {
            let (list, at, base) = &self.lists[below - 1];
            let rank = base + list[..*at].iter().map(|node| node.count).sum::<usize>();
            let children = fetch::<Node>(store, &list[*at].digest)?;
            self.lists[below] = (children, 0, rank);
        }
        Ok(true)
    }
}

/// What one level's edit leaves the level above: the labels of the nodes replaced and the nodes
/// written in their place, beside the superseded items it took out.
type Edited<T> = (BTreeSet<Label>, BTreeMap<Label, Node>, Vec<T>);

/// The written chunks of an update: the labels taken out, the entries put in, and their leaves.
type Rebuilt = (BTreeSet<Label>, BTreeMap<Label, Entry>, HashSet<PageDigest>);

/// One stretch an edit regrouped: the rank it started at, the nodes written and the superseded
/// ones consumed, the superseded items taken out, the chunks before and after when a search reads
/// them, and the label of the first node past it (empty past the level's end).
struct Cluster<T> {
    start: usize,
    built: Vec<Node>,
    consumed: Vec<Node>,
    removed: Vec<T>,
    previous: Vec<(Slot, usize, Option<PageDigest>)>,
    current: Vec<(Slot, usize, bool)>,
    /// The label of the first node past it, `None` past the level's end.
    reached: Option<Label>,
}

impl TextRoot {
    /// The root as its row stores it: hex of its length, its height and its nodes.
    pub(crate) fn encode(&self) -> String {
        let mut out = Out(Vec::new());
        out.count(self.length);
        out.count(self.height);
        out.0.extend(encode(&self.nodes));
        merge::bytes::hex(&out.0)
    }

    /// The root a row stores, or `None` for text no root encodes.
    pub(crate) fn decode(text: &str) -> Option<Self> {
        let bytes = merge::bytes::decode_hex(text).ok()?;
        let mut input = In(&bytes);
        let length = input.count()?;
        let height = input.count()?;
        let count = input.count()?;
        let mut nodes = Vec::with_capacity(count.min(bytes.len()));
        for _ in 0..count {
            nodes.push(Node::get(&mut input)?);
        }
        (input.0.is_empty() && height > 0).then_some(Self {
            length,
            height,
            nodes,
        })
    }

    /// Whether the projection holds no scalar.
    pub(crate) fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// The text this projection holds as a field renders it, read page by page: its string, and
    /// with `rich` its marks as `{ text, marks }`, each key's consecutive scalars under one value
    /// one mark.
    pub(crate) fn rendered(
        &self,
        store: &dyn PageStore,
        rich: bool,
    ) -> Result<value::Value, StorageError> {
        let mut text = String::with_capacity(self.length);
        let mut at = 0;
        // Each key's mark still open: where it starts and the value it holds.
        let mut open: BTreeMap<String, (usize, value::Value)> = BTreeMap::new();
        let mut marks = Vec::new();
        self.visit(store, &mut |run, named| {
            text.push_str(run);
            if !rich {
                return Ok(());
            }
            let count = run.chars().count();
            let mut held: Vec<(&str, value::Value)> = Vec::with_capacity(named.len());
            for mark in named {
                let value = super::project::canonical(&mark.value, 3, &mut |_, _| {
                    Err(corrupt("a text mark names a container"))
                })?;
                held.push((&mark.key, value));
            }
            let ended: Vec<String> = open
                .iter()
                .filter(|(key, (_, value))| {
                    !held
                        .iter()
                        .any(|(held, now)| *held == key.as_str() && now == value)
                })
                .map(|(key, _)| key.clone())
                .collect();
            for key in ended {
                if let Some((from, value)) = open.remove(&key) {
                    marks.push((from, at, key, value));
                }
            }
            for (key, value) in held {
                open.entry(key.to_owned()).or_insert((at, value));
            }
            at += count;
            Ok(())
        })?;
        if !rich {
            return Ok(value::Value::String(text));
        }
        for (key, (from, value)) in open {
            marks.push((from, at, key, value));
        }
        Ok(value::Value::Object(value::Object::from([
            ("text", value::Value::String(text)),
            ("marks", super::project::mark_runs(marks)),
        ])))
    }

    /// Hands every run of the projection to `visit`, in order.
    fn visit(&self, store: &dyn PageStore, visit: &mut RunVisit<'_>) -> Result<(), StorageError> {
        // Each level's pages still to read, the deepest last: a node page of the level, or at
        // level 1 the page of a chunk. Each level of the walk reads its pages into one buffer
        // and parses them in place, so a read allocates for the tree's depth, never per page
        // or per run, unless a run carries marks.
        let mut pending: Vec<(usize, PageDigest)> = self
            .nodes
            .iter()
            .rev()
            .map(|node| (self.height, node.digest))
            .collect();
        let mut below = Vec::new();
        let (mut list, mut chunk, mut leaf) = (Vec::new(), Vec::new(), Vec::new());
        while let Some((level, digest)) = pending.pop() {
            page(store, &digest, &mut list)?;
            if level > 1 {
                below.clear();
                listed(&list, Node::digest_in, &mut |digest| {
                    below.push(*digest);
                    Ok(())
                })?;
                pending.extend(below.iter().rev().map(|digest| (level - 1, *digest)));
                continue;
            }
            listed(&list, Entry::digest_in, &mut |entry| {
                page(store, entry, &mut chunk)?;
                listed(&chunk, Leaf::digest_in, &mut |digest| {
                    page(store, digest, &mut leaf)?;
                    Run::visit_in(&leaf, visit)
                })
            })?;
        }
        Ok(())
    }

    /// Pages for a text of `chunks` (label, visible count) in order, whose scalars from a rank
    /// `scalars` answers, written to `pages`.
    pub(crate) fn build(
        chunks: &[(u128, usize)],
        scalars: impl Fn(usize, usize) -> Vec<MaterializedTextScalar>,
        pages: &mut HashMap<PageDigest, Vec<u8>>,
        located: &mut Located,
    ) -> Result<Self, StorageError> {
        located.whole = true;
        let mut pages = Pages { written: pages };
        let empty = HashMap::<PageDigest, Vec<u8>>::default();
        let mut entries = Vec::with_capacity(chunks.len());
        let mut start = 0;
        for (label, count) in chunks {
            let (entry, _) = Self::rebuild(
                *label,
                *count,
                scalars(start, *count),
                None,
                &empty,
                &mut pages,
            )?;
            start += count;
            entries.push(entry);
        }
        Ok(Self::grown(
            1,
            Self::group(1, entries, &mut pages),
            &mut pages,
        ))
    }

    /// The projection after an edit: only the chunks `changes` names are rebuilt, and only the
    /// nodes whose items they changed are regrouped, each level from the start of the first node an
    /// edit reaches until its grouping meets a boundary the superseded tree drew; every other page
    /// is the one already stored.
    pub(crate) fn update(
        previous: &Self,
        store: &dyn PageStore,
        changes: &TextProjectionChanges,
        scalars: impl Fn(usize, usize) -> Vec<MaterializedTextScalar>,
        fresh: &mut HashMap<PageDigest, Vec<u8>>,
        located: &mut Located,
    ) -> Result<Self, StorageError> {
        if previous.nodes.is_empty() {
            let mut chunks = changes.written.clone();
            chunks.sort_unstable_by_key(|(_, rank, _)| *rank);
            let chunks = chunks
                .into_iter()
                .map(|(label, _, count)| (label, count))
                .collect::<Vec<_>>();
            return Self::build(&chunks, scalars, fresh, located);
        }
        let store = Memo {
            store,
            read: RefCell::new(HashMap::default()),
        };
        let mut pages = Pages { written: fresh };
        let (remove, insert, leaves) = previous.chunks(&store, changes, &scalars, &mut pages)?;
        let mut released = Vec::new();
        let mut windows = std::mem::take(&mut located.windows);
        let (mut replaced, mut written, removed) = previous.edit(
            &store,
            0,
            &remove,
            &insert,
            &mut pages,
            &mut released,
            Some(&mut windows),
        )?;
        Self::release(&store, removed, &insert, &leaves, &mut released)?;
        for level in 1..previous.height {
            if replaced.is_empty() && written.is_empty() {
                break;
            }
            let (above, nodes, _) = previous.edit::<Node>(
                &store,
                level,
                &replaced,
                &written,
                &mut pages,
                &mut released,
                None,
            )?;
            replaced = above;
            written = nodes;
        }
        let mut nodes = previous
            .nodes
            .iter()
            .filter(|node| !replaced.contains(&node.label))
            .cloned()
            .chain(written.into_values())
            .collect::<Vec<_>>();
        nodes.sort_by_key(|node| node.label);
        let (height, nodes) = Self::shrunk(previous.height, nodes, &store, &pages, &mut released)?;
        let root = Self::grown(height, nodes, &mut pages);
        located.windows = windows;
        located.released = released;
        Ok(root)
    }

    /// The written chunks rebuilt, each over the entry it superseded: the labels the edit takes
    /// out (every dropped and every rewritten chunk), the entries it puts in, and their leaves.
    fn chunks(
        &self,
        store: &dyn PageStore,
        changes: &TextProjectionChanges,
        scalars: &impl Fn(usize, usize) -> Vec<MaterializedTextScalar>,
        pages: &mut Pages<'_>,
    ) -> Result<Rebuilt, StorageError> {
        let mut remove = changes.dropped.iter().copied().collect::<BTreeSet<_>>();
        let mut insert = BTreeMap::new();
        let mut leaves = HashSet::default();
        for &(name, rank, count) in &changes.written {
            let held = self.entry(store, name)?;
            let (entry, built) = Self::rebuild(
                name,
                count,
                scalars(rank, count),
                held.as_ref(),
                store,
                pages,
            )?;
            leaves.extend(built.into_iter().map(|leaf| leaf.digest));
            remove.insert(name);
            insert.insert(name, entry);
        }
        Ok((remove, insert, leaves))
    }

    /// The superseded entries an edit took out that no new entry repeats go, with every leaf of
    /// theirs no rebuilt chunk kept.
    fn release(
        store: &dyn PageStore,
        removed: Vec<Entry>,
        insert: &BTreeMap<Label, Entry>,
        leaves: &HashSet<PageDigest>,
        released: &mut Vec<PageDigest>,
    ) -> Result<(), StorageError> {
        let kept = insert
            .values()
            .map(|entry| &entry.digest)
            .collect::<HashSet<_>>();
        for entry in removed {
            if kept.contains(&entry.digest) {
                continue;
            }
            for leaf in fetch::<Leaf>(store, &entry.digest)? {
                if !leaves.contains(&leaf.digest) {
                    released.push(leaf.digest);
                }
            }
            released.push(entry.digest);
        }
        Ok(())
    }

    /// The root's nodes taken down a level at a time while the level below fits the root, as a
    /// build would have stopped there.
    fn shrunk(
        mut height: usize,
        mut nodes: Vec<Node>,
        store: &dyn PageStore,
        pages: &Pages<'_>,
        released: &mut Vec<PageDigest>,
    ) -> Result<(usize, Vec<Node>), StorageError> {
        while height > 1 && nodes.iter().map(|node| node.items).sum::<usize>() <= ROOT_MOST {
            let mut below = Vec::new();
            for node in &nodes {
                below.extend(Self::read::<Node>(store, pages, &node.digest)?);
                released.push(node.digest);
            }
            nodes = below;
            height -= 1;
        }
        Ok((height, nodes))
    }

    /// The root over `nodes` of level `height`, grown a level at a time while they are more than
    /// it lists.
    fn grown(mut height: usize, mut nodes: Vec<Node>, pages: &mut Pages<'_>) -> Self {
        while nodes.len() > ROOT_MOST {
            height += 1;
            nodes = Self::group(height, nodes, pages);
        }
        Self {
            length: nodes.iter().map(|node| node.count).sum(),
            height,
            nodes,
        }
    }

    /// Groups `items` into nodes of `level` at the boundaries their first scalars draw.
    fn group<T: Item>(level: usize, items: Vec<T>, pages: &mut Pages<'_>) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut group = Vec::new();
        for item in items {
            let ends = boundary(level, item.first());
            group.push(item);
            if ends || group.len() == MOST {
                nodes.push(Self::node(&std::mem::take(&mut group), pages));
            }
        }
        if !group.is_empty() {
            nodes.push(Self::node(&group, pages));
        }
        nodes
    }

    fn node<T: Item>(items: &[T], pages: &mut Pages<'_>) -> Node {
        let count = items.iter().map(Item::count).sum();
        let (label, first) = items.first().map_or((0, [0; merge::SCALAR_BYTES]), |item| {
            (item.label(), *item.first())
        });
        Node {
            count,
            items: items.len(),
            label,
            first,
            digest: pages.put(encode(items)),
        }
    }

    /// A page this update wrote or the store holds.
    fn read<T: Paged>(
        store: &dyn PageStore,
        pages: &Pages<'_>,
        digest: &PageDigest,
    ) -> Result<Vec<T>, StorageError> {
        match pages.written.get(digest) {
            Some(bytes) => {
                let page = HashMap::from_iter([(*digest, bytes.clone())]);
                fetch(&page, digest)
            }
            None => fetch(store, digest),
        }
    }

    /// The place on level `level` of the node holding label `label`: the one with the greatest
    /// first label not after it, or the level's first node.
    fn path(
        &self,
        store: &dyn PageStore,
        level: usize,
        label: Label,
    ) -> Result<Path, StorageError> {
        let mut lists = Vec::with_capacity(self.height + 1 - level);
        let mut list = self.nodes.clone();
        let mut base = 0;
        let mut at_level = self.height;
        loop {
            let at = list
                .partition_point(|node| node.label <= label)
                .saturating_sub(1);
            let Some(node) = list.get(at) else {
                return Err(corrupt("an edit reaches a level holding no node"));
            };
            let rank = base + list[..at].iter().map(|node| node.count).sum::<usize>();
            let digest = node.digest;
            lists.push((list, at, base));
            if at_level == level {
                return Ok(Path { lists });
            }
            list = fetch::<Node>(store, &digest)?;
            base = rank;
            at_level -= 1;
        }
    }

    /// The superseded entry of chunk `label`, if the tree holds one.
    fn entry(&self, store: &dyn PageStore, label: Label) -> Result<Option<Entry>, StorageError> {
        let path = self.path(store, 1, label)?;
        Ok(fetch::<Entry>(store, &path.current().digest)?
            .into_iter()
            .find(|entry| entry.label == label))
    }

    /// Applies one level's edit — the items labelled in `remove` taken out, those in `insert`
    /// put in their place — and regroups the nodes above it: from the first node an edit reaches,
    /// through the nodes after it until a group ends where a superseded node ended, past which
    /// the grouping is the one already stored. Answers what that leaves the level above, and the
    /// superseded items taken out.
    #[expect(
        clippy::too_many_arguments,
        reason = "one level's edit reads the tree, the edit, and the update's outputs"
    )]
    fn edit<T: Item>(
        &self,
        store: &dyn PageStore,
        level: usize,
        remove: &BTreeSet<Label>,
        insert: &BTreeMap<Label, T>,
        pages: &mut Pages<'_>,
        released: &mut Vec<PageDigest>,
        mut windows: Option<&mut Vec<Window>>,
    ) -> Result<Edited<T>, StorageError> {
        let mut replaced = BTreeSet::new();
        let mut written = BTreeMap::new();
        let mut removed = Vec::new();
        let changed = remove
            .iter()
            .chain(insert.keys())
            .copied()
            .collect::<BTreeSet<_>>();
        // The label the last stretch reached: `Some(None)` past the level's end.
        let mut reached: Option<Option<Label>> = None;
        let mut delta = 0_isize;
        for label in changed {
            match reached {
                Some(None) => break,
                Some(Some(reached)) if label < reached => continue,
                _ => {}
            }
            let path = self.path(store, level + 1, label)?;
            let cluster = Self::regroup(
                store,
                level + 1,
                path,
                remove,
                insert,
                pages,
                windows.is_some(),
            )?;
            reached = Some(cluster.reached);
            removed.extend(cluster.removed);
            if let Some(windows) = windows.as_deref_mut() {
                let old = cluster
                    .previous
                    .iter()
                    .map(|(_, count, _)| count)
                    .sum::<usize>();
                let new = cluster
                    .current
                    .iter()
                    .map(|(_, count, _)| count)
                    .sum::<usize>();
                windows.push(Window {
                    previous: cluster.previous,
                    current: cluster.current,
                    start: cluster.start.saturating_add_signed(delta),
                });
                delta += isize::try_from(new).unwrap_or(isize::MAX)
                    - isize::try_from(old).unwrap_or(isize::MAX);
            }
            let fresh = cluster
                .built
                .iter()
                .map(|node| node.digest)
                .collect::<HashSet<_>>();
            let stale = cluster
                .consumed
                .iter()
                .map(|node| node.digest)
                .collect::<HashSet<_>>();
            for node in &cluster.consumed {
                if !fresh.contains(&node.digest) {
                    replaced.insert(node.label);
                    released.push(node.digest);
                }
            }
            for node in cluster.built {
                if stale.contains(&node.digest) {
                    pages.held(&node.digest);
                } else {
                    written.insert(node.label, node);
                }
            }
        }
        Ok((replaced, written, removed))
    }

    /// One stretch of an edit at `path`: the superseded nodes of level `above` from there,
    /// regrouped with the edit applied to their items until a group ends where one of them ended.
    fn regroup<T: Item>(
        store: &dyn PageStore,
        above: usize,
        mut path: Path,
        remove: &BTreeSet<Label>,
        insert: &BTreeMap<Label, T>,
        pages: &mut Pages<'_>,
        windowed: bool,
    ) -> Result<Cluster<T>, StorageError> {
        let mut lower = (!path.first()).then(|| path.current().label);
        let mut cluster = Cluster {
            start: path.rank(),
            built: Vec::new(),
            consumed: Vec::new(),
            removed: Vec::new(),
            previous: Vec::new(),
            current: Vec::new(),
            reached: None,
        };
        let mut group: Vec<T> = Vec::new();
        loop {
            let parent = path.current().clone();
            let mut ahead = path.clone();
            let next = ahead.advance(store)?.then(|| ahead.current().label);
            let mut items = fetch::<T>(store, &parent.digest)?.into_iter().peekable();
            let mut added = insert
                .range((
                    lower.map_or(std::ops::Bound::Unbounded, std::ops::Bound::Included),
                    next.map_or(std::ops::Bound::Unbounded, std::ops::Bound::Excluded),
                ))
                .peekable();
            loop {
                let item = match (items.peek(), added.peek()) {
                    (Some(old), Some((name, _))) if old.label() < **name => {
                        items.next().map(|item| (item, false))
                    }
                    (_, Some(_)) => added.next().map(|(_, item)| (item.clone(), true)),
                    (Some(_), None) => items.next().map(|item| (item, false)),
                    (None, None) => None,
                };
                let Some((item, fresh)) = item else { break };
                if !fresh {
                    if windowed {
                        cluster.previous.push((
                            Slot::Chunk(item.label()),
                            item.count(),
                            Some(*item.digest()),
                        ));
                    }
                    if remove.contains(&item.label()) {
                        cluster.removed.push(item);
                        continue;
                    }
                }
                if windowed {
                    cluster
                        .current
                        .push((Slot::Chunk(item.label()), item.count(), fresh));
                }
                let ends = boundary(above, item.first());
                group.push(item);
                if ends || group.len() == MOST {
                    cluster
                        .built
                        .push(Self::node(&std::mem::take(&mut group), pages));
                }
            }
            cluster.consumed.push(parent);
            match next {
                None => {
                    if !group.is_empty() {
                        cluster.built.push(Self::node(&group, pages));
                    }
                    return Ok(cluster);
                }
                Some(next) if group.is_empty() => {
                    cluster.reached = Some(next);
                    return Ok(cluster);
                }
                Some(next) => {
                    path = ahead;
                    lower = Some(next);
                }
            }
        }
    }

    /// Writes one chunk's leaves and chunk page; answers its entry and its leaves.
    fn rebuild(
        name: Label,
        count: usize,
        scalars: Vec<MaterializedTextScalar>,
        previous: Option<&Entry>,
        store: &dyn PageStore,
        pages: &mut Pages<'_>,
    ) -> Result<(Entry, Vec<Leaf>), StorageError> {
        let mut leaves = Vec::new();
        let mut first: Option<First> = None;
        let mut leaf: Vec<MaterializedTextScalar> = Vec::new();
        let flush = |leaf: &mut Vec<MaterializedTextScalar>,
                     leaves: &mut Vec<Leaf>,
                     pages: &mut Pages<'_>|
         -> Result<(), StorageError> {
            if !leaf.is_empty() {
                let count = leaf.len();
                leaves.push(Leaf {
                    count,
                    digest: pages.put(leaf_page(&std::mem::take(leaf))),
                });
            }
            Ok(())
        };
        for scalar in scalars {
            first.get_or_insert_with(|| first_of(&scalar.scalar_id));
            let ends = leaf_boundary(&scalar.scalar_id);
            leaf.push(scalar);
            if ends || leaf.len() == LEAF_MOST {
                flush(&mut leaf, &mut leaves, pages)?;
            }
        }
        flush(&mut leaf, &mut leaves, pages)?;
        let digest = pages.put(encode(&leaves));
        if let Some(previous) = previous {
            let held: Vec<Leaf> = fetch(store, &previous.digest).unwrap_or_default();
            let written: HashSet<PageDigest> = leaves
                .iter()
                .map(|leaf| leaf.digest)
                .chain([digest])
                .collect();
            for page in held
                .iter()
                .map(|leaf| &leaf.digest)
                .chain([&previous.digest])
                .filter(|held| written.contains(*held))
            {
                pages.held(page);
            }
        }
        Ok((
            Entry {
                digest,
                label: name,
                first: first.unwrap_or([0; merge::SCALAR_BYTES]),
                count,
            },
            leaves,
        ))
    }
}

/// The page named `expected`, read into `out`.
fn page(
    store: &dyn PageStore,
    expected: &PageDigest,
    out: &mut Vec<u8>,
) -> Result<(), StorageError> {
    if store.read_into(expected, out)? {
        Ok(())
    } else {
        Err(corrupt("a named page is missing"))
    }
}

/// Hands the digest each item of a node, chunk or leaf list page names to `visit`, read in
/// place by `digest_in`.
fn listed(
    bytes: &[u8],
    digest_in: fn(&mut In<'_>) -> Option<PageDigest>,
    visit: &mut dyn FnMut(&PageDigest) -> Result<(), StorageError>,
) -> Result<(), StorageError> {
    let undecoded = || corrupt("a page does not decode");
    let mut input = In(bytes);
    let count = input.count().ok_or_else(undecoded)?;
    for _ in 0..count {
        visit(&digest_in(&mut input).ok_or_else(undecoded)?)?;
    }
    if input.0.is_empty() {
        Ok(())
    } else {
        Err(undecoded())
    }
}

fn fetch<T: Paged>(store: &dyn PageStore, expected: &PageDigest) -> Result<Vec<T>, StorageError> {
    let bytes = store
        .read(expected)?
        .ok_or_else(|| corrupt("a named page is missing"))?;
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

/// A leaf page of `scalars`, as [`encode`] writes their runs: an insertion's consecutive
/// offsets, under the same marks, share one run. It is written straight from the scalars, so a
/// leaf of one-scalar runs (a keystroke each) costs its page, not an allocation a run.
pub(super) fn leaf_page(scalars: &[MaterializedTextScalar]) -> Vec<u8> {
    let continues = |previous: &MaterializedTextScalar, scalar: &MaterializedTextScalar| {
        previous.marks == scalar.marks
            && previous.scalar_id.operation_id == scalar.scalar_id.operation_id
            && previous.scalar_id.scalar_offset.checked_add(1)
                == Some(scalar.scalar_id.scalar_offset)
    };
    let starts = |at: usize| at == 0 || !continues(&scalars[at - 1], &scalars[at]);
    let mut out = Out(Vec::new());
    out.count((0..scalars.len()).filter(|at| starts(*at)).count());
    let mut at = 0;
    while let Some(first) = scalars.get(at) {
        let mut end = at + 1;
        while end < scalars.len() && !starts(end) {
            end += 1;
        }
        let run = &scalars[at..end];
        out.fixed(first.scalar_id.operation_id.as_bytes());
        out.count(usize::from(first.scalar_id.scalar_offset));
        out.count(run.iter().map(|scalar| scalar.value.len_utf8()).sum());
        for scalar in run {
            let mut utf8 = [0; 4];
            out.0
                .extend_from_slice(scalar.value.encode_utf8(&mut utf8).as_bytes());
        }
        out.count(first.marks.len());
        for mark in &first.marks {
            out.text(&mark.key);
            out.fixed(mark.operation_id.as_bytes());
            out.bytes(&super::canonical::Canonical::encode(&mark.value));
        }
        at = end;
    }
    out.0
}
