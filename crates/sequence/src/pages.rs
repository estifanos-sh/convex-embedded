//! The visible digest (protocol §2.5) of every kind: each container's leaves, keyed and ordered
//! by its kind's rule, grouped into content-defined pages hashed to one tree, and the container's
//! root over its tree (or its slot). A nested container is its parent's slot by its root, so a
//! field has one root. `sequence/kinds/pages.ts` computes the same bytes.
//!
//! The tree is history-independent, so the pages an edit writes are the pages of the tree after
//! it that the tree before it lacks: what a store keeping the pages incrementally writes, which the
//! cost harness counts without keeping them so.

use std::collections::HashSet;

use crate::id::Hash;
use crate::text::pages::leaves;
use crate::text::visible::Run;

use crate::op::{Id, Step};
use crate::schema::Kind;
use crate::state::{child, kind_at, mark_runs, Char, Container, State};
use crate::value::{Bytes, Value};

const LEVEL_CAP: u32 = 51;

/// A page's id and the bytes a store would keep for it.
pub type Page = ([u8; 32], usize);

#[derive(Default)]
pub struct Pager {
    /// Every page built, when the caller counts them.
    pub pages: Option<Vec<Page>>,
}

fn level(key: &[u8]) -> u32 {
    let hash = Hash::of("level", &[key]);
    let mut zeros = 0u32;
    for byte in hash {
        if byte == 0 {
            zeros += 8;
        } else {
            zeros += byte.leading_zeros();
            break;
        }
    }
    (zeros / 5).min(LEVEL_CAP)
}

fn opt(out: &mut Bytes, id: Option<&Id>) {
    out.opt_id(id);
}

/// One item of a page under construction: its digest, the level that closes a page after it,
/// and its stored size.
struct Item {
    digest: [u8; 32],
    lvl: u32,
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

    fn page(&mut self, level: u32, items: &[Item]) -> Item {
        let mut bytes = Vec::with_capacity(5 + 32 * items.len());
        bytes.push(u8::try_from(level).unwrap_or(u8::MAX));
        bytes.extend_from_slice(&u32::try_from(items.len()).unwrap_or(u32::MAX).to_be_bytes());
        for item in items {
            bytes.extend_from_slice(&item.digest);
        }
        let digest = Hash::of("page", &[&bytes]);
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
            return Hash::of("tree", &[&[0xFF]]);
        }
        let mut items: Vec<Item> = leaves
            .into_iter()
            .map(|(key, leaf)| Item {
                digest: Hash::of("leaf", &[&leaf]),
                lvl: level(&key),
                size: leaf.len(),
            })
            .collect();
        let mut at = 0u32;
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
                return Hash::of(
                    "tree",
                    &[&[u8::try_from(at).unwrap_or(u8::MAX)], &top.digest],
                );
            }
            if !open.is_empty() {
                made.push(self.page(at, &open));
            }
            items = made;
            at += 1;
        }
    }

    /// `slot = 0x00 ‖ val(v) | 0x01 ‖ kind ‖ root(c)`.
    fn slot(&mut self, state: &State, path: &[Step], out: &mut Bytes) {
        let tag = kind_at(&state.kind, path).map_or(0, Kind::tag);
        out.u8(1);
        out.u8(tag);
        let root = self.container(state, path);
        out.raw(&root);
    }

    fn container(&mut self, state: &State, path: &[Step]) -> [u8; 32] {
        let Some(kind) = kind_at(&state.kind, path) else {
            return [0; 32];
        };
        let tag = kind.tag();
        let root = |tree: &[u8; 32]| Hash::of("root", &[&[tag], tree]);
        match (kind, state.get(path)) {
            (Kind::Text, Some(Container::Text(chars))) => {
                let tree = self.tree(text_leaves(chars));
                root(&tree)
            }
            (Kind::Rich, Some(Container::Text(chars))) => {
                let text = self.tree(text_leaves(chars));
                let marks = self.tree(mark_leaves(chars));
                Hash::of("root", &[&[tag], &text, &marks])
            }
            (Kind::List(_), Some(Container::Seq(seq))) => {
                let mut leaves = Vec::new();
                for atom in seq.list(None) {
                    let mut leaf = Bytes::default();
                    leaf.u8(0x03);
                    leaf.id(&atom.id);
                    self.slot(state, &child(path, Step::Item(atom.id)), &mut leaf);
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
                    let mut leaf = Bytes::default();
                    leaf.u8(0x04);
                    leaf.id(&atom.id);
                    opt(&mut leaf, parent.as_ref());
                    self.slot(state, &child(path, Step::Item(atom.id)), &mut leaf);
                    leaves.push((atom.id.bytes().to_vec(), leaf.0));
                    stack.push((Some(atom.id), 0));
                }
                let tree = self.tree(leaves);
                root(&tree)
            }
            (Kind::Map(fields), Some(Container::Map(plain))) => {
                let mut entries: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
                for (key, value) in plain {
                    let mut name = Bytes::default();
                    name.str(key);
                    let mut leaf = Bytes::default();
                    leaf.u8(0x05);
                    leaf.raw(&name.0);
                    leaf.u8(0);
                    leaf.raw(&value.digest());
                    entries.push((name.0, leaf.0));
                }
                for (key, _) in fields {
                    let mut name = Bytes::default();
                    name.str(key);
                    let mut leaf = Bytes::default();
                    leaf.u8(0x05);
                    leaf.raw(&name.0);
                    self.slot(state, &child(path, Step::Key(key.clone())), &mut leaf);
                    entries.push((name.0, leaf.0));
                }
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                let tree = self.tree(entries);
                root(&tree)
            }
            (Kind::Set, Some(Container::Set(members))) => {
                let mut leaves = Vec::new();
                for (key, value) in members {
                    let mut leaf = Bytes::default();
                    leaf.u8(0x06);
                    leaf.lp(key);
                    leaf.raw(&value.digest());
                    leaves.push((key.clone(), leaf.0));
                }
                let tree = self.tree(leaves);
                root(&tree)
            }
            (Kind::Count, Some(Container::Count(count))) => {
                Hash::of("root", &[&[tag, 0], &Value::Num(*count).digest()])
            }
            (Kind::Cell, Some(Container::Cell(value))) => {
                Hash::of("root", &[&[tag, 0], &value.digest()])
            }
            _ => [0; 32],
        }
    }
}

/// A text's leaves: maximal id-consecutive runs cut at clocks that are multiples of 256, each
/// `0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8)` keyed by its first scalar.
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
    leaves(&runs)
        .into_iter()
        .map(|run| {
            let mut leaf = Bytes::default();
            leaf.u8(0x01);
            leaf.id(&run.first);
            leaf.raw(&u16::try_from(run.len()).unwrap_or(u16::MAX).to_be_bytes());
            leaf.str(&run.text);
            (run.first.bytes().to_vec(), leaf.0)
        })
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
            let mut name = Bytes::default();
            name.id(&first);
            name.str(&key);
            let mut leaf = Bytes::default();
            leaf.u8(0x0A);
            leaf.id(&first);
            leaf.id(&last);
            leaf.str(&key);
            leaf.raw(&value.digest());
            (name.0, leaf.0)
        })
        .collect()
}
