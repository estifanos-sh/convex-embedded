//! A text container's rendered scalars as content-addressed pages: the device's paged, persistent
//! projection of one text field.
//!
//! The projection is derived. It is built from the engine that canonical history hydrates and is
//! verified page by page against the digests its root names; a page that does not hash to the
//! digest its parent names is refused, never served.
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

use merge::hash::{HashMap, HashSet};

use merge::engine::{MaterializedTextMark, MaterializedTextScalar, TextProjectionChanges};
use merge::protocol::CanonicalValue;
use merge::{OperationId, ScalarId};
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

/// Where a projection's pages live. A durable store answers by digest; a missing page is `None`.
#[cfg_attr(
    not(feature = "testkit"),
    expect(
        unreachable_pub,
        reason = "reached from tests/ through the testkit feature"
    )
)]
pub trait PageStore {
    fn read(&self, digest: &PageDigest) -> Result<Option<Vec<u8>>, StorageError>;
}

/// The insertion index a stored projection keeps beside its pages.
pub(crate) trait PageIndex {
    /// The label of the chunk holding offset `offset` of insertion `insert`, and the ordinal of
    /// its leaf in that chunk; `None` where the index holds none.
    fn locate(&self, insert: &str, offset: u16) -> Result<Option<(String, usize)>, StorageError>;
}

/// What a build changed in the insertion index: the chunks rebuilt or dropped, whose index rows
/// go, and where each run of an insertion starts in a rebuilt chunk.
#[derive(Default)]
pub(crate) struct Located {
    pub(crate) rebuilt: Vec<String>,
    pub(crate) dropped: Vec<String>,
    /// Chunk label, insertion, first offset and leaf ordinal of every run start and leaf start.
    pub(crate) starts: Vec<(String, String, u16, usize)>,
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
pub(crate) struct Window {
    previous: Vec<(String, usize, String)>,
    current: Vec<(String, usize, bool)>,
    start: usize,
}

#[cfg_attr(
    feature = "testkit",
    expect(
        clippy::implicit_hasher,
        reason = "the trait is public only to tests/, over this one map"
    )
)]
impl PageStore for HashMap<PageDigest, Vec<u8>> {
    fn read(&self, digest: &PageDigest) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.get(digest).cloned())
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

/// One leaf of a chunk page: the scalars it holds and its digest.
#[derive(Clone)]
struct Leaf {
    count: usize,
    digest: String,
}

/// One order chunk's scalars: its label, its visible count, and the chunk page listing the
/// leaves that hold them.
#[derive(Clone)]
struct Entry {
    label: String,
    /// The chunk's first scalar, which draws where the node above it ends.
    first: String,
    count: usize,
    digest: String,
}

/// A node above the chunks: its page lists the entries of the chunks under it (a node of level
/// one) or the nodes of the level below. It carries the scalars under it, how many items its page
/// lists, and its first chunk's label and first scalar, which place it and draw where its own
/// parent ends.
#[derive(Clone)]
struct Node {
    count: usize,
    items: usize,
    label: String,
    first: String,
    digest: String,
}

/// An item a node's page lists: a chunk entry, or a node of the level below.
trait Item: Paged + Clone {
    fn label(&self) -> &str;
    fn first(&self) -> &str;
    fn count(&self) -> usize;
    fn digest(&self) -> &str;
}

impl Item for Entry {
    fn label(&self) -> &str {
        &self.label
    }

    fn first(&self) -> &str {
        &self.first
    }

    fn count(&self) -> usize {
        self.count
    }

    fn digest(&self) -> &str {
        &self.digest
    }
}

impl Item for Node {
    fn label(&self) -> &str {
        &self.label
    }

    fn first(&self) -> &str {
        &self.first
    }

    fn count(&self) -> usize {
        self.count
    }

    fn digest(&self) -> &str {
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

fn unhex(text: &str) -> Result<Vec<u8>, StorageError> {
    merge::bytes::decode_hex(text).map_err(|_| corrupt("a page names a malformed identity"))
}

/// The text a chunk page's leaves hold.
fn chunk_text(store: &dyn PageStore, digest: &str) -> Result<String, StorageError> {
    let mut text = String::new();
    for leaf in fetch::<Leaf>(store, digest)? {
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
/// replaced and the engine's scalars near the rest, never the whole text; `None` when the chunks
/// kept are not in the order the superseded root held them, or when a word's context reaches
/// another stretch the update regrouped, which only a whole reread settles.
pub(crate) fn changes(
    windows: &[Window],
    length: usize,
    store: &dyn PageStore,
    scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
) -> Result<Option<Vec<(String, String)>>, StorageError> {
    let mut out = Vec::new();
    for (at, window) in windows.iter().enumerate() {
        let floor = at
            .checked_sub(1)
            .and_then(|before| windows.get(before))
            .map_or(0, Window::end);
        let ceiling = windows.get(at + 1).map_or(length, |after| after.start);
        let Some(pairs) = window.changes(floor, ceiling, length, store, scalars)? else {
            return Ok(None);
        };
        out.extend(pairs);
    }
    Ok(Some(out))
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

    fn changes(
        &self,
        floor: usize,
        ceiling: usize,
        length: usize,
        store: &dyn PageStore,
        scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
    ) -> Result<Option<Vec<(String, String)>>, StorageError> {
        let previous = &self.previous;
        let chunks = &self.current;
        let held: HashMap<&str, (usize, usize)> = previous
            .iter()
            .enumerate()
            .map(|(at, (label, count, _))| (label.as_str(), (at, *count)))
            .collect();
        let mut starts = Vec::with_capacity(chunks.len() + 1);
        let mut start = self.start;
        // Each new chunk's index among the old ones when the update kept it.
        let mut kept: Vec<Option<usize>> = Vec::with_capacity(chunks.len());
        let mut last = None;
        for (label, count, written) in chunks {
            starts.push(start);
            start += count;
            let old = held
                .get(label.as_str())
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
            let (Some(left), Some(right)) = (
                left_context(scalars, starts[new_lo], floor),
                right_context(scalars, starts[new_hi], ceiling, length),
            ) else {
                return Ok(None);
            };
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
}

/// The kept text before rank `at` back to the nearest character that is not alphanumeric, read a
/// block at a time; `None` when it reaches `floor` first and `floor` is not the text's start.
fn left_context(
    scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
    mut at: usize,
    floor: usize,
) -> Option<String> {
    let mut left = String::new();
    while at > floor {
        let take = (at - floor).min(64);
        let block: Vec<char> = scalars(at - take, take)
            .into_iter()
            .map(|scalar| scalar.value)
            .collect();
        if let Some(cut) = block.iter().rposition(|c| !c.is_alphanumeric()) {
            left.insert_str(0, &block[cut + 1..].iter().collect::<String>());
            return Some(left);
        }
        left.insert_str(0, &block.iter().collect::<String>());
        at -= take;
    }
    (floor == 0).then_some(left)
}

/// The kept text from rank `at` on to the nearest character that is not alphanumeric; `None` when
/// it reaches `ceiling` first and `ceiling` is not the text's end.
fn right_context(
    scalars: &dyn Fn(usize, usize) -> Vec<MaterializedTextScalar>,
    mut at: usize,
    ceiling: usize,
    length: usize,
) -> Option<String> {
    let mut right = String::new();
    while at < ceiling {
        let take = (ceiling - at).min(64);
        let block: Vec<char> = scalars(at, take)
            .into_iter()
            .map(|scalar| scalar.value)
            .collect();
        if let Some(cut) = block.iter().position(|c| !c.is_alphanumeric()) {
            right.extend(&block[..cut]);
            return Some(right);
        }
        right.extend(block);
        at += take;
    }
    (ceiling == length).then_some(right)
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
            out.bytes(&super::canonical::Canonical::encode(&mark.value));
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
                value: super::canonical::Canonical::decode(input.bytes()?).ok()?,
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

impl Paged for Leaf {
    fn put(&self, out: &mut Out) {
        out.count(self.count);
        out.text(&self.digest);
    }

    fn get(input: &mut In<'_>) -> Option<Self> {
        Some(Self {
            count: input.count()?,
            digest: input.text()?,
        })
    }
}

impl Paged for Node {
    fn put(&self, out: &mut Out) {
        out.count(self.count);
        out.count(self.items);
        out.text(&self.label);
        out.text(&self.first);
        out.text(&self.digest);
    }

    fn get(input: &mut In<'_>) -> Option<Self> {
        Some(Self {
            count: input.count()?,
            items: input.count()?,
            label: input.text()?,
            first: input.text()?,
            digest: input.text()?,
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

#[cold]
#[inline(never)]
fn corrupt(reason: &str) -> StorageError {
    StorageError::Invariant(format!("text projection refused: {reason}"))
}

/// Whether a node of `level` ends after the item whose first scalar is `first`: drawn from that
/// scalar's identity, not its position or order label, so neither an edit elsewhere nor a relabel
/// moves any other group, and each level draws apart from the one below.
fn boundary(level: usize, first: &str) -> bool {
    let hash = Sha256::new()
        .chain_update(b"text-projection/node")
        .chain_update(u64::try_from(level).unwrap_or(u64::MAX).to_le_bytes())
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

    /// A page the store already holds is not written again.
    fn held(&mut self, digest: &str) {
        if let Ok(page) = named(digest) {
            self.written.remove(&page);
        }
    }
}

/// The superseded tree's pages as one update reads them: each read once, however many walks pass
/// it.
struct Memo<'a> {
    store: &'a dyn PageStore,
    read: RefCell<HashMap<PageDigest, Option<Vec<u8>>>>,
}

impl PageStore for Memo<'_> {
    fn read(&self, digest: &PageDigest) -> Result<Option<Vec<u8>>, StorageError> {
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
type Edited<T> = (BTreeSet<String>, BTreeMap<String, Node>, Vec<T>);

/// The written chunks of an update: the labels taken out, the entries put in, and their leaves.
type Rebuilt = (BTreeSet<String>, BTreeMap<String, Entry>, HashSet<String>);

/// One stretch an edit regrouped: the rank it started at, the nodes written and the superseded
/// ones consumed, the superseded items taken out, the chunks before and after when a search reads
/// them, and the label of the first node past it (empty past the level's end).
struct Cluster<T> {
    start: usize,
    built: Vec<Node>,
    consumed: Vec<Node>,
    removed: Vec<T>,
    previous: Vec<(String, usize, String)>,
    current: Vec<(String, usize, bool)>,
    reached: String,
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
                format!("{label:032x}"),
                *count,
                scalars(start, *count),
                None,
                &empty,
                &mut pages,
                located,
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
        let (remove, insert, leaves) =
            previous.chunks(&store, changes, &scalars, &mut pages, located)?;
        let mut released = Vec::new();
        let mut windows = Vec::new();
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
        nodes.sort_by(|left, right| left.label.cmp(&right.label));
        let (height, nodes) = Self::shrunk(previous.height, nodes, &store, &pages, &mut released)?;
        let root = Self::grown(height, nodes, &mut pages);
        located.windows = windows;
        located.released = released
            .iter()
            .map(|digest| named(digest))
            .collect::<Result<_, _>>()?;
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
        located: &mut Located,
    ) -> Result<Rebuilt, StorageError> {
        let mut remove = changes
            .dropped
            .iter()
            .map(|label| format!("{label:032x}"))
            .collect::<BTreeSet<_>>();
        let mut insert = BTreeMap::new();
        let mut leaves = HashSet::default();
        for (label, rank, count) in &changes.written {
            let name = format!("{label:032x}");
            let held = self.entry(store, &name)?;
            let (entry, built) = Self::rebuild(
                name.clone(),
                *count,
                scalars(*rank, *count),
                held.as_ref(),
                store,
                pages,
                located,
            )?;
            leaves.extend(built.into_iter().map(|leaf| leaf.digest));
            remove.insert(name.clone());
            insert.insert(name, entry);
        }
        located.dropped.extend(
            remove
                .iter()
                .filter(|label| !insert.contains_key(*label))
                .cloned(),
        );
        Ok((remove, insert, leaves))
    }

    /// The superseded entries an edit took out that no new entry repeats go, with every leaf of
    /// theirs no rebuilt chunk kept.
    fn release(
        store: &dyn PageStore,
        removed: Vec<Entry>,
        insert: &BTreeMap<String, Entry>,
        leaves: &HashSet<String>,
        released: &mut Vec<String>,
    ) -> Result<(), StorageError> {
        let kept = insert
            .values()
            .map(|entry| entry.digest.as_str())
            .collect::<HashSet<_>>();
        for entry in removed {
            if kept.contains(entry.digest.as_str()) {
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
        released: &mut Vec<String>,
    ) -> Result<(usize, Vec<Node>), StorageError> {
        while height > 1 && nodes.iter().map(|node| node.items).sum::<usize>() <= ROOT_MOST {
            let mut below = Vec::new();
            for node in &nodes {
                below.extend(Self::read::<Node>(store, pages, &node.digest)?);
                released.push(node.digest.clone());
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
        let (label, first) = items.first().map_or_else(Default::default, |item| {
            (item.label().to_owned(), item.first().to_owned())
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
        digest: &str,
    ) -> Result<Vec<T>, StorageError> {
        let fresh = named(digest)?;
        match pages.written.get(&fresh) {
            Some(bytes) => {
                let page = HashMap::from_iter([(fresh, bytes.clone())]);
                fetch(&page, digest)
            }
            None => fetch(store, digest),
        }
    }

    /// The place on level `level` of the node holding label `label`: the one with the greatest
    /// first label not after it, or the level's first node.
    fn path(&self, store: &dyn PageStore, level: usize, label: &str) -> Result<Path, StorageError> {
        let mut lists = Vec::with_capacity(self.height + 1 - level);
        let mut list = self.nodes.clone();
        let mut base = 0;
        let mut at_level = self.height;
        loop {
            let at = list
                .partition_point(|node| node.label.as_str() <= label)
                .saturating_sub(1);
            let Some(node) = list.get(at) else {
                return Err(corrupt("an edit reaches a level holding no node"));
            };
            let rank = base + list[..at].iter().map(|node| node.count).sum::<usize>();
            let digest = node.digest.clone();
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
    fn entry(&self, store: &dyn PageStore, label: &str) -> Result<Option<Entry>, StorageError> {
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
        remove: &BTreeSet<String>,
        insert: &BTreeMap<String, T>,
        pages: &mut Pages<'_>,
        released: &mut Vec<String>,
        mut windows: Option<&mut Vec<Window>>,
    ) -> Result<Edited<T>, StorageError> {
        let mut replaced = BTreeSet::new();
        let mut written = BTreeMap::new();
        let mut removed = Vec::new();
        let changed = remove
            .iter()
            .chain(insert.keys())
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        let mut reached: Option<String> = None;
        let mut delta = 0_isize;
        for label in changed {
            match reached.as_deref() {
                Some("") => break,
                Some(reached) if label < reached => continue,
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
                .map(|node| node.digest.as_str())
                .collect::<HashSet<_>>();
            let stale = cluster
                .consumed
                .iter()
                .map(|node| node.digest.as_str())
                .collect::<HashSet<_>>();
            for node in &cluster.consumed {
                if !fresh.contains(node.digest.as_str()) {
                    replaced.insert(node.label.clone());
                    released.push(node.digest.clone());
                }
            }
            for node in cluster.built {
                if stale.contains(node.digest.as_str()) {
                    pages.held(&node.digest);
                } else {
                    written.insert(node.label.clone(), node);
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
        remove: &BTreeSet<String>,
        insert: &BTreeMap<String, T>,
        pages: &mut Pages<'_>,
        windowed: bool,
    ) -> Result<Cluster<T>, StorageError> {
        let mut lower = (!path.first()).then(|| path.current().label.clone());
        let mut cluster = Cluster {
            start: path.rank(),
            built: Vec::new(),
            consumed: Vec::new(),
            removed: Vec::new(),
            previous: Vec::new(),
            current: Vec::new(),
            reached: String::new(),
        };
        let mut group: Vec<T> = Vec::new();
        loop {
            let parent = path.current().clone();
            let mut ahead = path.clone();
            let next = ahead.advance(store)?.then(|| ahead.current().label.clone());
            let mut items = fetch::<T>(store, &parent.digest)?.into_iter().peekable();
            let mut added = insert
                .range::<str, _>((
                    lower
                        .as_deref()
                        .map_or(std::ops::Bound::Unbounded, std::ops::Bound::Included),
                    next.as_deref()
                        .map_or(std::ops::Bound::Unbounded, std::ops::Bound::Excluded),
                ))
                .peekable();
            loop {
                let item = match (items.peek(), added.peek()) {
                    (Some(old), Some((name, _))) if old.label() < name.as_str() => {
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
                            item.label().to_owned(),
                            item.count(),
                            item.digest().to_owned(),
                        ));
                    }
                    if remove.contains(item.label()) {
                        cluster.removed.push(item);
                        continue;
                    }
                }
                if windowed {
                    cluster
                        .current
                        .push((item.label().to_owned(), item.count(), fresh));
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
                    cluster.reached = next;
                    return Ok(cluster);
                }
                Some(next) => {
                    path = ahead;
                    lower = Some(next);
                }
            }
        }
    }

    /// Writes one chunk's leaves and chunk page, recording its run starts in `located`; answers
    /// its entry and its leaves.
    fn rebuild(
        name: String,
        count: usize,
        scalars: Vec<MaterializedTextScalar>,
        previous: Option<&Entry>,
        store: &dyn PageStore,
        pages: &mut Pages<'_>,
        located: &mut Located,
    ) -> Result<(Entry, Vec<Leaf>), StorageError> {
        let mut leaves = Vec::new();
        let mut first = String::new();
        let mut leaf: Vec<MaterializedTextScalar> = Vec::new();
        let flush = |leaf: &mut Vec<MaterializedTextScalar>,
                     leaves: &mut Vec<Leaf>,
                     pages: &mut Pages<'_>|
         -> Result<(), StorageError> {
            if !leaf.is_empty() {
                let count = leaf.len();
                leaves.push(Leaf {
                    count,
                    digest: pages.put(encode(&runs(&std::mem::take(leaf))?)),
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
            let held: Vec<Leaf> = fetch(store, &previous.digest).unwrap_or_default();
            for page in held
                .iter()
                .map(|leaf| &leaf.digest)
                .chain([&previous.digest])
                .filter(|held| *held == &digest || leaves.iter().any(|leaf| &leaf.digest == *held))
            {
                pages.held(page);
            }
        }
        Ok((
            Entry {
                digest,
                label: name,
                first,
                count,
            },
            leaves,
        ))
    }

    pub(crate) fn length(&self) -> usize {
        self.length
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn interior_count(&self) -> usize {
        self.nodes.len()
    }

    /// The shown scalar `id` (`insert/offset`), found through the insertion index and the one
    /// path of nodes down to the chunk holding it, or `None` when the text shows no such scalar.
    pub(crate) fn scalar(
        &self,
        store: &dyn PageStore,
        index: &dyn PageIndex,
        id: &str,
    ) -> Result<Option<MaterializedTextScalar>, StorageError> {
        let Some((insert, offset)) = id
            .rsplit_once('/')
            .and_then(|(insert, offset)| Some((insert, offset.parse::<u16>().ok()?)))
        else {
            return Ok(None);
        };
        let Some((label, leaf)) = index.locate(insert, offset)? else {
            return Ok(None);
        };
        if self.nodes.is_empty() {
            return Ok(None);
        }
        let Some(entry) = self.entry(store, &label)? else {
            return Ok(None);
        };
        let Some(leaf) = fetch::<Leaf>(store, &entry.digest)?.into_iter().nth(leaf) else {
            return Ok(None);
        };
        Ok(expand(fetch(store, &leaf.digest)?)?
            .into_iter()
            .find(|scalar| scalar.scalar_id == id))
    }

    /// The pages `previous` names that this root does not, for a projection built whole: every
    /// page either reaches, compared. An update answers its own in [`Located::released`].
    pub(crate) fn released(
        &self,
        previous: &Self,
        old: &dyn PageStore,
        new: &dyn PageStore,
    ) -> Result<Vec<PageDigest>, StorageError> {
        let kept = self.pages(new)?;
        previous
            .pages(old)?
            .into_iter()
            .filter(|page| !kept.contains(page))
            .map(|page| named(&page))
            .collect()
    }

    /// Every page this root reaches.
    fn pages(&self, store: &dyn PageStore) -> Result<HashSet<String>, StorageError> {
        let mut pages = HashSet::default();
        let mut level = self.nodes.clone();
        for height in (1..=self.height).rev() {
            let mut below = Vec::new();
            for node in level {
                pages.insert(node.digest.clone());
                if height > 1 {
                    below.extend(fetch::<Node>(store, &node.digest)?);
                } else {
                    for entry in fetch::<Entry>(store, &node.digest)? {
                        for leaf in fetch::<Leaf>(store, &entry.digest)? {
                            pages.insert(leaf.digest);
                        }
                        pages.insert(entry.digest);
                    }
                }
            }
            level = below;
        }
        Ok(pages)
    }

    /// The scalars from rank `start` onward, read from `store` a page at a time. Each page is
    /// checked against the digest its parent names before any of it is served.
    pub(crate) fn scalars<'a>(
        &'a self,
        store: &'a dyn PageStore,
        start: usize,
    ) -> TextPageReader<'a> {
        TextPageReader {
            height: self.height,
            store,
            nodes: vec![self.nodes.clone().into_iter()],
            entries: Vec::new().into_iter(),
            leaves: Vec::new().into_iter(),
            leaf: Vec::new().into_iter(),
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
        .read(&expected)?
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

/// A walk over a projection's scalars from one rank: whole nodes, chunks and leaves before the
/// start are skipped by their counts, never read.
pub(crate) struct TextPageReader<'a> {
    height: usize,
    store: &'a dyn PageStore,
    /// The nodes still to walk on each level, the root's first.
    nodes: Vec<std::vec::IntoIter<Node>>,
    entries: std::vec::IntoIter<Entry>,
    leaves: std::vec::IntoIter<Leaf>,
    leaf: std::vec::IntoIter<MaterializedTextScalar>,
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
                self.leaves = fetch::<Leaf>(self.store, &entry.digest)?.into_iter();
                continue;
            }
            let level = self.height + 1 - self.nodes.len();
            let Some(nodes) = self.nodes.last_mut() else {
                return Ok(false);
            };
            let Some(node) = nodes.next() else {
                self.nodes.pop();
                continue;
            };
            if self.skip >= node.count {
                self.skip -= node.count;
                continue;
            }
            if level == 1 {
                self.entries = fetch::<Entry>(self.store, &node.digest)?.into_iter();
            } else {
                self.nodes
                    .push(fetch::<Node>(self.store, &node.digest)?.into_iter());
            }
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
