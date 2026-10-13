//! The visible digest (protocol §2.5): what renders, with its identities, hashed history-
//! independently. Its grammar frames integers fixed-width and big-endian and a variable part as
//! `lp(x) = u32be(len) ‖ x`; each hash is `H(domain, bytes)` under a registered `visible/*`
//! domain. A container's leaves, keyed and ordered by its kind's rule, close a content-defined page
//! after an item whose key's level exceeds the page's, pages of pages up to the first level that
//! closes none, and the container's root is over that tree (or its slot). A nested container is
//! its parent's slot by its root, so a field has one root. `Pager` computes a whole state's root;
//! a text field's store keeps its tree paged (`text::pages`), hashed by the same primitives.
//! `packages/embedded/src/sequence/digest.ts` computes the same bytes.

use std::collections::HashSet;

use value::{Domain, Value};

use crate::id::Id;
use crate::op::Step;
use crate::schema::Kind;
use crate::state::{mark_runs, Char, Container, State};
use crate::text::visible::{Run, Runs};
use crate::values::Values;

const LEVEL_CAP: u8 = 51;

/// The role tag of a text's leaves and of a rich text's marks.
pub(crate) const TEXT: u8 = 0x01;
pub(crate) const MARK: u8 = 0x0A;

/// A leaf's or a page's bytes, framed as the grammar frames them.
#[derive(Default)]
pub struct Grammar(pub Vec<u8>);

impl Grammar {
    pub fn byte(&mut self, value: u8) -> &mut Self {
        self.0.push(value);
        self
    }

    pub fn u16(&mut self, value: u16) -> &mut Self {
        self.0.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn u32(&mut self, value: u32) -> &mut Self {
        self.0.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend_from_slice(bytes);
        self
    }

    /// `lp(x) = u32be(len) ‖ x`.
    pub fn lp(&mut self, bytes: &[u8]) -> &mut Self {
        self.u32(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
        self.raw(bytes)
    }

    pub fn id(&mut self, id: &Id) -> &mut Self {
        self.raw(&id.bytes())
    }

    /// `opt(x)`: `0x00`, or `0x01 ‖ x`.
    pub fn opt_id(&mut self, id: Option<&Id>) -> &mut Self {
        match id {
            None => self.byte(0),
            Some(id) => self.byte(1).id(id),
        }
    }

    /// `val(v)`.
    pub fn value(&mut self, value: &Value) -> &mut Self {
        self.raw(&Values::digest(value))
    }
}

pub struct Digest;

impl Digest {
    /// `H(leaf, leaf bytes)`.
    #[must_use]
    pub fn leaf(bytes: &[u8]) -> [u8; 32] {
        Domain::VISIBLE_LEAF.hash(bytes)
    }

    /// `⌊clz256(H(level, key))/5⌋`, capped at 51: the content-defined boundary a key makes.
    #[must_use]
    pub fn level(key: &[u8]) -> u8 {
        let hash = Domain::VISIBLE_LEVEL.hash(key);
        let mut zeros = 0u32;
        for byte in hash {
            if byte == 0 {
                zeros += 8;
            } else {
                zeros += byte.leading_zeros();
                break;
            }
        }
        u8::try_from(zeros / 5).unwrap_or(LEVEL_CAP).min(LEVEL_CAP)
    }

    /// `H(page, u8(level) ‖ u32be(count) ‖ child digests)`.
    #[must_use]
    pub fn page(level: u8, digests: &[[u8; 32]]) -> [u8; 32] {
        let mut bytes = Grammar(Vec::with_capacity(5 + 32 * digests.len()));
        bytes
            .byte(level)
            .u32(u32::try_from(digests.len()).unwrap_or(u32::MAX));
        for digest in digests {
            bytes.raw(digest);
        }
        Domain::VISIBLE_PAGE.hash(&bytes.0)
    }

    /// `tree(L) = H(tree, u8(top) ‖ digest(top))`, `tree(∅) = H(tree, 0xFF)`.
    #[must_use]
    pub fn tree(top: Option<([u8; 32], u8)>) -> [u8; 32] {
        match top {
            None => Domain::VISIBLE_TREE.hash(&[0xFF]),
            Some((page, level)) => {
                let mut bytes = Grammar(Vec::with_capacity(33));
                bytes.byte(level).raw(&page);
                Domain::VISIBLE_TREE.hash(&bytes.0)
            }
        }
    }

    /// `H(root, parts)`: `kind ‖ tree`, `0x02 ‖ tree(text) ‖ tree(marks)`, or `kind ‖ slot`.
    #[must_use]
    pub fn root(parts: &[u8]) -> [u8; 32] {
        Domain::VISIBLE_ROOT.hash(parts)
    }

    /// A text field's root over the tree whose top is `top`.
    #[must_use]
    pub fn text(top: Option<([u8; 32], u8)>) -> [u8; 32] {
        let mut parts = Grammar::default();
        parts.byte(TEXT).raw(&Self::tree(top));
        Self::root(&parts.0)
    }
}

/// A whole state's root, every page built from scratch.
#[derive(Default)]
pub struct Pager {
    /// Every page built, when the caller counts them: its digest and the bytes a store would
    /// keep for it.
    pub pages: Option<Vec<([u8; 32], usize)>>,
}

/// One item of a page under construction: its digest, the level that closes a page after it,
/// and its stored size.
struct Item {
    digest: [u8; 32],
    lvl: u8,
    size: usize,
}

impl Pager {
    #[must_use]
    pub fn counting() -> Self {
        Self {
            pages: Some(Vec::new()),
        }
    }

    /// The field's root.
    pub fn root(&mut self, state: &State) -> [u8; 32] {
        self.container(state, &[])
    }

    fn page(&mut self, level: u8, items: &[Item]) -> Item {
        let digests: Vec<[u8; 32]> = items.iter().map(|item| item.digest).collect();
        let digest = Digest::page(level, &digests);
        let size = 5 + if level == 0 {
            items.iter().map(|item| item.size).sum()
        } else {
            items.len() * 37
        };
        if let Some(pages) = &mut self.pages {
            pages.push((digest, size));
        }
        Item {
            digest,
            lvl: items.last().map_or(0, |item| item.lvl),
            size,
        }
    }

    /// `tree(L)`: the leaves' pages, each closing after an item whose key's level exceeds the
    /// page's, then pages of those pages, up to the first level that closes none.
    fn tree(&mut self, leaves: Vec<(Vec<u8>, Vec<u8>)>) -> [u8; 32] {
        if leaves.is_empty() {
            return Digest::tree(None);
        }
        let mut items: Vec<Item> = leaves
            .into_iter()
            .map(|(key, leaf)| Item {
                digest: Digest::leaf(&leaf),
                lvl: Digest::level(&key),
                size: leaf.len(),
            })
            .collect();
        let mut at = 0u8;
        loop {
            let mut made = Vec::new();
            let mut open = Vec::new();
            let mut closed = 0;
            for item in items {
                let ends = item.lvl > at;
                open.push(item);
                if ends {
                    made.push(self.page(at, &open));
                    open.clear();
                    closed += 1;
                }
            }
            if closed == 0 {
                let top = self.page(at, &open);
                return Digest::tree(Some((top.digest, at)));
            }
            if !open.is_empty() {
                made.push(self.page(at, &open));
            }
            items = made;
            at += 1;
        }
    }

    /// `slot = 0x00 ‖ val(v) | 0x01 ‖ kind ‖ root(c)`.
    fn slot(&mut self, state: &State, path: &[Step], out: &mut Grammar) {
        match Kind::at(&state.kind, path) {
            Some(Kind::Value) | None => {
                out.byte(0).value(state.plain(path).unwrap_or(&Value::Null));
            }
            Some(kind) => {
                let tag = kind.tag();
                let root = self.container(state, path);
                out.byte(1).byte(tag).raw(&root);
            }
        }
    }

    fn container(&mut self, state: &State, path: &[Step]) -> [u8; 32] {
        let Some(kind) = Kind::at(&state.kind, path) else {
            return [0; 32];
        };
        let tag = kind.tag();
        let root = |tree: &[u8; 32]| {
            let mut parts = Grammar::default();
            parts.byte(tag).raw(tree);
            Digest::root(&parts.0)
        };
        match (kind, state.get(path)) {
            (Kind::Text, Some(Container::Text(chars))) => {
                let tree = self.tree(text_leaves(chars));
                root(&tree)
            }
            (Kind::Rich, Some(Container::Text(chars))) => {
                let text = self.tree(text_leaves(chars));
                let marks = self.tree(mark_leaves(chars));
                let mut parts = Grammar::default();
                parts.byte(tag).raw(&text).raw(&marks);
                Digest::root(&parts.0)
            }
            (Kind::List(_), Some(Container::Seq(seq))) => {
                let mut leaves = Vec::new();
                for atom in seq.list(None) {
                    let mut leaf = Grammar::default();
                    leaf.byte(0x03).id(&atom.id);
                    self.slot(state, &Step::child(path, Step::Item(atom.id)), &mut leaf);
                    leaves.push((atom.id.bytes().to_vec(), leaf.0));
                }
                let tree = self.tree(leaves);
                root(&tree)
            }
            (Kind::Tree(_), Some(Container::Seq(seq))) => {
                let mut leaves = Vec::new();
                let mut stack: Vec<(Option<Id>, usize)> = vec![(None, 0)];
                let mut seen = HashSet::new();
                while let Some((parent, index)) = stack.pop() {
                    let Some(atom) = seq.list(parent.as_ref()).get(index) else {
                        continue;
                    };
                    stack.push((parent, index + 1));
                    if !seen.insert(atom.id) {
                        continue;
                    }
                    let mut leaf = Grammar::default();
                    leaf.byte(0x04).id(&atom.id).opt_id(parent.as_ref());
                    self.slot(state, &Step::child(path, Step::Item(atom.id)), &mut leaf);
                    leaves.push((atom.id.bytes().to_vec(), leaf.0));
                    stack.push((Some(atom.id), 0));
                }
                let tree = self.tree(leaves);
                root(&tree)
            }
            (Kind::Map(fields), Some(Container::Map(plain))) => {
                // Ordered by the key's own UTF-8 bytes: `lp(key)` is framing, not order.
                let mut entries: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
                for (key, value) in plain {
                    let mut leaf = Grammar::default();
                    leaf.byte(0x05).lp(key.as_bytes()).byte(0).value(value);
                    entries.push((key.as_bytes().to_vec(), leaf.0));
                }
                for (key, _) in fields {
                    let mut leaf = Grammar::default();
                    leaf.byte(0x05).lp(key.as_bytes());
                    self.slot(state, &Step::child(path, Step::Key(key.clone())), &mut leaf);
                    entries.push((key.as_bytes().to_vec(), leaf.0));
                }
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                // Keyed `lp(key)`, ordered by the key alone.
                let entries = entries
                    .into_iter()
                    .map(|(key, leaf)| {
                        let mut name = Grammar::default();
                        name.lp(&key);
                        (name.0, leaf)
                    })
                    .collect();
                let tree = self.tree(entries);
                root(&tree)
            }
            (Kind::Set, Some(Container::Set(members))) => {
                let mut leaves = Vec::new();
                for (key, value) in members {
                    let mut leaf = Grammar::default();
                    leaf.byte(0x06).lp(key).value(value);
                    leaves.push((key.clone(), leaf.0));
                }
                let tree = self.tree(leaves);
                root(&tree)
            }
            (Kind::Count, Some(Container::Count(count))) => {
                let mut parts = Grammar::default();
                parts.byte(tag).byte(0).value(&Value::Float64(*count));
                Digest::root(&parts.0)
            }
            (Kind::Cell, Some(Container::Cell(Some(value)))) => {
                let mut parts = Grammar::default();
                parts.byte(tag).byte(0).value(value);
                Digest::root(&parts.0)
            }
            _ => [0; 32],
        }
    }
}

/// A text's leaves: maximal id-consecutive runs cut at clocks that are multiples of 256, keyed by
/// their first scalar.
fn text_leaves(chars: &[Char]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut runs: Vec<Run> = Vec::new();
    let mut last: Option<Id> = None;
    for char in chars {
        match runs.last_mut() {
            Some(run) if last.is_some_and(|last| last.precedes(&char.id)) => {
                run.text.push(char.ch);
            }
            _ => runs.push(Run {
                first: char.id,
                text: char.ch.to_string(),
            }),
        }
        last = Some(char.id);
    }
    Runs::leaves(&runs)
        .into_iter()
        .map(|run| (run.first.bytes().to_vec(), run.leaf()))
        .collect()
}

/// A rich text's mark leaves, `0x0A ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ val(value)`, keyed
/// `scalar(first) ‖ lp(key)` and ordered by (rank, key).
fn mark_leaves(chars: &[Char]) -> Vec<(Vec<u8>, Vec<u8>)> {
    mark_runs(chars)
        .into_iter()
        .map(|(from, to, key, value)| {
            let first = chars[from as usize].id;
            let last = chars[to as usize - 1].id;
            let mut name = Grammar::default();
            name.id(&first).lp(key.as_bytes());
            let mut leaf = Grammar::default();
            leaf.byte(MARK)
                .id(&first)
                .id(&last)
                .lp(key.as_bytes())
                .value(&value);
            (name.0, leaf.0)
        })
        .collect()
}
