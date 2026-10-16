//! The visible digest (protocol §2.5): what renders, with its identities, hashed history-
//! independently. Its grammar frames integers fixed-width and big-endian and a variable part as
//! `lp(x) = u32be(len) ‖ x`; each hash is `H(domain, bytes)` under a registered `visible/*`
//! domain. A container's leaves, keyed and ordered by its kind's rule, close a content-defined page
//! after an item whose key's level exceeds the page's, pages of pages up to the first level that
//! closes none, and the container's root is over that tree (or its slot). A nested container is
//! its parent's slot by its root, so a field has one root. `Pager` computes a whole state's root.
//! `packages/embedded/src/sequence/digest.ts` computes the same bytes.

use rustc_hash::{FxHashMap, FxHashSet};

use value::{Domain, Value};

use crate::diff::{mark_runs, Char};
use crate::id::{Id, ID};
use crate::op::{Path, Step};
use crate::schema::Kind;
use crate::state::{Container, State};
use crate::text::visible::{Run, Runs};
use crate::values::Values;

const LEVEL_CAP: u8 = 51;

/// The role tag of a text's leaves and of a rich text's marks.
pub(crate) const TEXT: u8 = 0x01;
pub(crate) const RICH: u8 = 0x02;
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
        Self::leveled(&Domain::VISIBLE_LEVEL.hash(key))
    }

    /// The level of a leaf that weighs `bytes` in a tree whose pages close about every `budget`
    /// bytes: its key's `level`, and at least 1 when `u32be(H(level, key)[28..32]) / 2^32` falls
    /// below `bytes / budget`, so a page closes after a heavy leaf as often as it holds `budget`
    /// bytes.
    #[must_use]
    pub fn sized(key: &[u8], bytes: u64, budget: u64) -> u8 {
        let hash = Domain::VISIBLE_LEVEL.hash(key);
        let level = Self::leveled(&hash);
        if level > 0 {
            return level;
        }
        let tail = u64::from(u32::from_be_bytes([hash[28], hash[29], hash[30], hash[31]]));
        u8::from(u128::from(tail) * u128::from(budget) < u128::from(bytes) << 32)
    }

    fn leveled(hash: &[u8; 32]) -> u8 {
        let mut zeros = 0u32;
        for &byte in hash {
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

/// A whole state's root. A pager that remembers (`Pager::remembering`) keeps what it hashed:
/// each container's root, and in each tree its leaves by key with what their bytes are a function
/// of and each level's pages by their first child. Kept beside one state as it changes and told
/// the paths it changed on (`Pager::rehash`), it walks only the containers on those paths and
/// hashes again only the leaves whose values changed and the pages over them, never the state.
/// One built afresh (`Pager::default`) hashes everything.
#[derive(Default)]
pub struct Pager {
    /// Every page built, when the caller counts them: its digest and the bytes a store would
    /// keep for it.
    pub pages: Option<Vec<([u8; 32], usize)>>,
    memory: Option<FxHashMap<Vec<u8>, Memo>>,
    /// Each container's root as last hashed, by its path's bytes, when remembering.
    roots: FxHashMap<Vec<u8>, [u8; 32]>,
    /// The containers to walk again: every one, or those on the paths changed since the last root.
    dirty: Option<FxHashSet<Vec<u8>>>,
}

/// One item of a page under construction: its digest, the level that closes a page after it,
/// and its stored size.
#[derive(Clone, Copy)]
struct Item {
    digest: [u8; 32],
    lvl: u8,
    size: usize,
}

/// One level's pages by their first child's digest: their children's digests, and the page.
type Level = FxHashMap<[u8; 32], (Vec<[u8; 32]>, Item)>;

/// What a leaf's bytes are a function of, as a tree's memory holds it: its framing, and its values
/// unhashed.
#[derive(PartialEq)]
enum Held {
    Raw(Vec<u8>),
    Value(Value),
}

/// What one container's tree last hashed: each leaf by its name, with its inputs, its item and the
/// walk that last saw it, and each level's pages.
#[derive(Default)]
struct Memo {
    leaves: FxHashMap<Vec<u8>, (Vec<Held>, Item, u64)>,
    pages: Vec<Level>,
    walk: u64,
}

/// A part of a leaf's bytes: framing, or a value hashed as `val(v)`.
enum Part<'a> {
    Raw(Vec<u8>),
    Value(&'a Value),
}

/// One leaf of a container's tree: the key its level is drawn from, which also names it in its
/// tree's memory, and its bytes in parts.
struct Leaf<'a> {
    name: Vec<u8>,
    parts: Vec<Part<'a>>,
}

impl Leaf<'_> {
    /// Whether `held` are this leaf's inputs, compared without hashing.
    fn same(&self, held: &[Held]) -> bool {
        self.parts.len() == held.len()
            && self.parts.iter().zip(held).all(|pair| match pair {
                (Part::Raw(bytes), Held::Raw(kept)) => bytes == kept,
                (Part::Value(value), Held::Value(kept)) => *value == kept,
                _ => false,
            })
    }

    fn held(&self) -> Vec<Held> {
        self.parts
            .iter()
            .map(|part| match part {
                Part::Raw(bytes) => Held::Raw(bytes.clone()),
                Part::Value(value) => Held::Value((*value).clone()),
            })
            .collect()
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = Grammar::default();
        for part in &self.parts {
            match part {
                Part::Raw(bytes) => out.raw(bytes),
                Part::Value(value) => out.value(value),
            };
        }
        out.0
    }

    fn item(&self) -> Item {
        let bytes = self.bytes();
        Item {
            digest: Digest::leaf(&bytes),
            lvl: Digest::level(&self.name),
            size: bytes.len(),
        }
    }
}

/// `slot = 0x00 ‖ val(v) | 0x01 ‖ kind ‖ root(c)`, as a leaf's parts.
enum Slot<'a> {
    Value(&'a Value),
    Container(u8, [u8; 32]),
}

impl<'a> Slot<'a> {
    fn parts(self, mut head: Vec<u8>) -> Vec<Part<'a>> {
        match self {
            Self::Value(value) => {
                head.push(0);
                vec![Part::Raw(head), Part::Value(value)]
            }
            Self::Container(tag, root) => {
                head.push(1);
                head.push(tag);
                head.extend_from_slice(&root);
                vec![Part::Raw(head)]
            }
        }
    }
}

const NULL: Value = Value::Null;

impl Pager {
    #[must_use]
    pub fn counting() -> Self {
        Self {
            pages: Some(Vec::new()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn remembering() -> Self {
        Self {
            memory: Some(FxHashMap::default()),
            ..Self::default()
        }
    }

    /// The field's root, every container walked.
    pub fn root(&mut self, state: &State) -> [u8; 32] {
        self.dirty = None;
        self.roots.clear();
        self.container(state, &[])
    }

    /// The field's root, `state` having changed since this pager's last root of it only on
    /// `touched`: the containers there and every container they nest in. A container off them
    /// answers the root it last hashed.
    pub fn rehash(&mut self, state: &State, touched: &[Path]) -> [u8; 32] {
        if self.memory.is_none() || self.roots.is_empty() {
            return self.root(state);
        }
        let mut dirty = FxHashSet::default();
        for path in touched {
            for end in 0..=path.len() {
                dirty.insert(Step::bytes(&path[..end]));
            }
        }
        self.dirty = Some(dirty);
        self.container(state, &[])
    }

    /// A container's root: the one last hashed when it lies off every changed path.
    fn container(&mut self, state: &State, path: &[Step]) -> [u8; 32] {
        let remembers = self.memory.is_some();
        let scope = Step::bytes(path);
        if let (true, Some(dirty)) = (remembers, &self.dirty) {
            if !dirty.contains(&scope) {
                if let Some(root) = self.roots.get(&scope) {
                    return *root;
                }
            }
        }
        let root = self.hash(state, path, scope.clone());
        if remembers {
            self.roots.insert(scope, root);
        }
        root
    }

    fn page(&mut self, memo: &Memo, next: &mut Level, level: u8, items: &[Item]) -> Item {
        let digests: Vec<[u8; 32]> = items.iter().map(|item| item.digest).collect();
        let first = digests.first().copied();
        if let Some(first) = first {
            if let Some((children, item)) = memo
                .pages
                .get(usize::from(level))
                .and_then(|pages| pages.get(&first))
            {
                if *children == digests {
                    let item = *item;
                    next.insert(first, (digests, item));
                    return item;
                }
            }
        }
        let digest = Digest::page(level, &digests);
        let size = 5 + if level == 0 {
            items.iter().map(|item| item.size).sum()
        } else {
            items.len() * 37
        };
        if let Some(pages) = &mut self.pages {
            pages.push((digest, size));
        }
        let item = Item {
            digest,
            lvl: items.last().map_or(0, |item| item.lvl),
            size,
        };
        if let Some(first) = first {
            if self.memory.is_some() {
                next.insert(first, (digests, item));
            }
        }
        item
    }

    /// `tree(L)`: the leaves' pages, each closing after an item whose key's level exceeds the
    /// page's, then pages of those pages, up to the first level that closes none. `scope` names
    /// the tree in the pager's memory.
    fn tree(&mut self, scope: Vec<u8>, leaves: &[Leaf<'_>]) -> [u8; 32] {
        let remembers = self.memory.is_some();
        let mut memo = self
            .memory
            .as_mut()
            .and_then(|memory| memory.remove(&scope))
            .unwrap_or_default();
        if leaves.is_empty() {
            if remembers {
                self.memory
                    .get_or_insert_with(FxHashMap::default)
                    .insert(scope, Memo::default());
            }
            return Digest::tree(None);
        }
        memo.walk += 1;
        let walk = memo.walk;
        let mut items: Vec<Item> = Vec::with_capacity(leaves.len());
        for leaf in leaves {
            if !remembers {
                items.push(leaf.item());
                continue;
            }
            let item = match memo.leaves.get_mut(&leaf.name) {
                Some((held, item, seen)) if leaf.same(held) => {
                    *seen = walk;
                    *item
                }
                _ => {
                    let item = leaf.item();
                    memo.leaves
                        .insert(leaf.name.clone(), (leaf.held(), item, walk));
                    item
                }
            };
            items.push(item);
        }
        if memo.leaves.len() > leaves.len() {
            memo.leaves.retain(|_, (_, _, seen)| *seen == walk);
        }
        let mut pages = Vec::new();
        let mut at = 0u8;
        let root = loop {
            let mut next = FxHashMap::default();
            let mut made = Vec::new();
            let mut open = Vec::new();
            let mut closed = 0;
            for item in items {
                let ends = item.lvl > at;
                open.push(item);
                if ends {
                    made.push(self.page(&memo, &mut next, at, &open));
                    open.clear();
                    closed += 1;
                }
            }
            if closed == 0 {
                let top = self.page(&memo, &mut next, at, &open);
                pages.push(next);
                break Digest::tree(Some((top.digest, at)));
            }
            if !open.is_empty() {
                made.push(self.page(&memo, &mut next, at, &open));
            }
            pages.push(next);
            items = made;
            at += 1;
        };
        if let Some(memory) = &mut self.memory {
            memo.pages = pages;
            memory.insert(scope, memo);
        }
        root
    }

    /// A slot's content: a plain value, or a nested container's root under its kind's tag.
    fn slot<'s>(&mut self, state: &'s State, path: &[Step]) -> Slot<'s> {
        match Kind::at(&state.kind, path) {
            Some(Kind::Value) | None => Slot::Value(state.plain(path).unwrap_or(&NULL)),
            Some(kind) => Slot::Container(kind.tag(), self.container(state, path)),
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm a kind, as the grammar spells them"
    )]
    fn hash(&mut self, state: &State, path: &[Step], scope: Vec<u8>) -> [u8; 32] {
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
                let tree = self.tree(scope, &text_leaves(chars));
                root(&tree)
            }
            (Kind::Rich, Some(Container::Text(chars))) => {
                let text = self.tree(scope.clone(), &text_leaves(chars));
                let mut marks = scope;
                marks.push(0xFF);
                let marks = self.tree(marks, &mark_leaves(chars));
                let mut parts = Grammar::default();
                parts.byte(tag).raw(&text).raw(&marks);
                Digest::root(&parts.0)
            }
            (Kind::List(_), Some(Container::Seq(seq))) => {
                let mut leaves = Vec::new();
                for atom in seq.list(None) {
                    // Room for the slot's tag, kind and root, which `Slot::parts` appends.
                    let mut head = Vec::with_capacity(1 + ID + 2 + 32);
                    head.push(0x03);
                    head.extend_from_slice(&atom.id.bytes());
                    let slot = self.slot(state, &Step::child(path, Step::Item(atom.id)));
                    leaves.push(Leaf {
                        name: atom.id.bytes().to_vec(),
                        parts: slot.parts(head),
                    });
                }
                let tree = self.tree(scope, &leaves);
                root(&tree)
            }
            (Kind::Tree(_), Some(Container::Seq(seq))) => {
                let mut leaves = Vec::new();
                let mut stack: Vec<(Option<Id>, usize)> = vec![(None, 0)];
                let mut seen = FxHashSet::default();
                while let Some((parent, index)) = stack.pop() {
                    let Some(atom) = seq.list(parent.as_ref()).get(index) else {
                        continue;
                    };
                    stack.push((parent, index + 1));
                    if !seen.insert(atom.id) {
                        continue;
                    }
                    let mut head = Grammar::default();
                    head.byte(0x04).id(&atom.id).opt_id(parent.as_ref());
                    let slot = self.slot(state, &Step::child(path, Step::Item(atom.id)));
                    leaves.push(Leaf {
                        name: atom.id.bytes().to_vec(),
                        parts: slot.parts(head.0),
                    });
                    stack.push((Some(atom.id), 0));
                }
                let tree = self.tree(scope, &leaves);
                root(&tree)
            }
            (Kind::Map(fields), Some(Container::Map(plain))) => {
                // Ordered by the key's own UTF-8 bytes: `lp(key)` is framing, not order.
                let mut entries: Vec<(&[u8], Vec<Part<'_>>)> = Vec::new();
                for (key, value) in plain {
                    let mut head = Grammar::default();
                    head.byte(0x05).lp(key.as_bytes());
                    entries.push((key.as_bytes(), Slot::Value(value).parts(head.0)));
                }
                for (key, _) in fields {
                    let mut head = Grammar::default();
                    head.byte(0x05).lp(key.as_bytes());
                    let slot = self.slot(state, &Step::child(path, Step::Key(key.clone())));
                    entries.push((key.as_bytes(), slot.parts(head.0)));
                }
                entries.sort_by(|a, b| a.0.cmp(b.0));
                // Keyed `lp(key)`, ordered by the key alone.
                let leaves: Vec<Leaf<'_>> = entries
                    .into_iter()
                    .map(|(key, parts)| {
                        let mut name = Grammar::default();
                        name.lp(key);
                        Leaf {
                            name: name.0,
                            parts,
                        }
                    })
                    .collect();
                let tree = self.tree(scope, &leaves);
                root(&tree)
            }
            (Kind::Set, Some(Container::Set(members))) => {
                let leaves: Vec<Leaf<'_>> = members
                    .iter()
                    .map(|(key, value)| {
                        let mut head = Grammar::default();
                        head.byte(0x06).lp(key);
                        Leaf {
                            name: key.clone(),
                            parts: vec![Part::Raw(head.0), Part::Value(value)],
                        }
                    })
                    .collect();
                let tree = self.tree(scope, &leaves);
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
fn text_leaves(chars: &[Char]) -> Vec<Leaf<'static>> {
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
        .map(|run| Leaf {
            name: run.first.bytes().to_vec(),
            parts: vec![Part::Raw(run.leaf())],
        })
        .collect()
}

/// A rich text's mark leaves, `0x0A ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ val(value)`, keyed
/// `scalar(first) ‖ lp(key)` and ordered by (rank, key).
fn mark_leaves(chars: &[Char]) -> Vec<Leaf<'static>> {
    mark_runs(chars)
        .into_iter()
        .map(|(from, to, key, value)| {
            let first = chars[from as usize].id;
            let last = chars[to as usize - 1].id;
            let mut name = Grammar::default();
            name.id(&first).lp(key.as_bytes());
            let mut head = Grammar::default();
            head.byte(MARK).id(&first).id(&last).lp(key.as_bytes());
            let mut tail = Grammar::default();
            tail.value(&value);
            Leaf {
                name: name.0,
                parts: vec![Part::Raw(head.0), Part::Raw(tail.0)],
            }
        })
        .collect()
}
