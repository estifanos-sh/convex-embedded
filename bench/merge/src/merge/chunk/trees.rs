//! Trees over the chunk core (arch/writers/wtree.md): a deployment folding rows of tree ops into a
//! router of key chunks under an id index whose entries hold each node's parent, and devices that author every change as a whole-tree write diffed against their view:
//! the same fold, run over the head they last received and their own pending records, so a device
//! mirrors every revert and flip. Every node's value carries a unique identity. The oracle applies
//! each record in commit order by the rules alone, over plain maps: the last committed move
//! stands, a move under the node's own subtree is no work, a drop retracts the subtree, an op on a
//! retracted node is no work, and no record is undone for its depth
//! (docs/spec/runtime/limits/fields.yaml, Depth). At every fold: each standing node once, none lost or extra, its parent, key and
//! value as the oracle's, and the fold's flips the oracle's.
//!
//! `packages/embedded/bench/walker/chunktrees.ts` is the same harness over the TypeScript core.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Content, Fold};
use sequence::chunk::items::{Ids, Index, Item, ItemId, Items, Node, Placed};
use sequence::chunk::key::{Author, El, Inc, Run, Who, resolve};
use sequence::chunk::list;
use sequence::chunk::map::Maps;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Chars, Seg, Span, Text};
use sequence::chunk::tree::{self, Standing};
use sequence::chunk::writers::Writers;
use sequence::{Kind, Writer};
use serde_json::json;
use value::{Object, Value};

use super::lists::Store;
use super::world::{Out, Random, fault, ratio, writer};

const DEPLOYMENT: Author = Author::deployment(Who::Index(0));
const NONE: usize = usize::MAX;
const PALETTE: [f64; 5] = [0.0, -0.0, f64::NAN, 1.5, 2.5];

fn seeder() -> Writer {
    writer(0)
}

/// A node's value: its identity `n` and two keys a write sets on its own, `a` and `b`.
fn valued(identity: u64) -> Value {
    let mut object = Object::new();
    object.insert("a", Value::Float64(0.0));
    object.insert("b", Value::Float64(0.0));
    #[expect(clippy::cast_precision_loss, reason = "identities stay far below 2^53")]
    object.insert("n", Value::Float64(identity as f64));
    Value::Object(object)
}

fn same(a: &Value, b: &Value) -> bool {
    a.encode() == b.encode()
}

/// The keys of `len` nodes of `run` from its first offset: one segment, or one a node with
/// `apart`.
fn keyed(run: &Run, len: usize, apart: bool) -> Text {
    let width = if apart { 1 } else { len };
    Text::new(
        (0..len)
            .step_by(width.max(1))
            .map(|off| Seg {
                run: Run::clone(run),
                off: i64::try_from(off).unwrap_or(i64::MAX),
                len: width,
                text: Chars::default(),
            })
            .collect(),
    )
}

/// The deployment's tree: its router, chunks and id index, folded a round at a time.
#[derive(Clone)]
pub(super) struct Tree {
    router: Router,
    store: Store,
    maps: Maps,
    index: Index,
    next: Inc,
    version: u32,
    bound: Bound,
    rekeys: usize,
    splits: usize,
    documents: usize,
    parts: [usize; 3],
    ops: usize,
    cycles: usize,
    climbed: usize,
}

impl Tree {
    /// `n` nodes in key chunks of `per`: node 0 a root, each later one a root with odds 0.1 and
    /// otherwise a child of a random earlier node above the last level, ids the deployment's.
    fn new(n: usize, per: usize, bound: Bound, levels: usize, random: &mut Random) -> Out<Self> {
        Self::seeded(n, per, bound, levels, random, false)
    }

    /// [`Tree::new`], each node's key a segment of its own with `apart`, as a field typed one node
    /// a write holds them until a fold re-keys it.
    fn seeded(
        n: usize,
        per: usize,
        bound: Bound,
        levels: usize,
        random: &mut Random,
        apart: bool,
    ) -> Out<Self> {
        let mut parents: Vec<Option<usize>> = Vec::with_capacity(n);
        let mut level: Vec<usize> = Vec::with_capacity(n);
        for at in 0..n {
            let parent = if at == 0 || random.next() < 0.1 {
                None
            } else {
                let pick = random.below(at);
                (level.get(pick).copied().unwrap_or(levels) < levels).then_some(pick)
            };
            level.push(parent.and_then(|p| level.get(p)).map_or(1, |l| l + 1));
            parents.push(parent);
        }
        let id = |at: usize| ItemId {
            author: DEPLOYMENT,
            counter: i64::try_from(at).unwrap_or(i64::MAX),
        };
        let mut chunks = Vec::new();
        let mut entries = Vec::with_capacity(n);
        let ids: Vec<usize> = (0..n).collect();
        for (at, group) in ids.chunks(per.max(1)).enumerate() {
            let inc = u32::try_from(at + 1).unwrap_or(u32::MAX);
            let run: Run = Rc::from([El::inc(inc)].as_slice());
            for (off, node) in group.iter().enumerate() {
                entries.push(Placed {
                    id: id(*node),
                    run: Run::clone(&run),
                    off: i64::try_from(off).unwrap_or(i64::MAX),
                    node: Some(Node {
                        parent: parents.get(*node).copied().flatten().map(id),
                    }),
                    floor: None,
                });
            }
            let items = group
                .iter()
                .map(|node| Item {
                    id: id(*node),
                    value: valued(u64::try_from(*node).unwrap_or(0)),
                    keyed: None,
                })
                .collect();
            let keys = keyed(&run, group.len(), apart);
            chunks.push(Chunk::list(inc, keys, Items { list: items }));
        }
        if chunks.is_empty() {
            chunks.push(Chunk::list(1, Text::default(), Items::default()));
        }
        let mut next = u32::try_from(chunks.len()).unwrap_or(u32::MAX);
        let empty = ItemId {
            author: DEPLOYMENT,
            counter: 0,
        };
        let (index, ids) = list::index(entries, &bound, &mut next, 0, empty).map_err(fault)?;
        let router = Router::new(
            chunks
                .iter()
                .map(|chunk| Entry {
                    inc: chunk.inc,
                    version: 0,
                    chars: u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX),
                })
                .collect(),
        );
        let mut store = Store::default();
        for chunk in chunks {
            store.chunks.insert(chunk.inc, chunk);
        }
        for each in ids {
            store.ids.insert(each.number, each);
        }
        Ok(Self {
            router,
            store,
            maps: Maps::default(),
            index,
            next,
            version: 1,
            bound,
            rekeys: 0,
            splits: 0,
            documents: 0,
            parts: [0; 3],
            ops: 0,
            cycles: 0,
            climbed: 0,
        })
    }

    /// One fold over records in commit order, each by its writer of index `own`: whether each
    /// was flipped. `bound` none folds as a device's view does, re-keying nothing.
    fn fold(&mut self, records: &[(u32, &[Op])], bound: Option<Bound>) -> Out<Vec<bool>> {
        let mut fold = Fold::new(
            Content::Tree,
            self.router.clone(),
            &self.maps,
            &mut self.store,
        )
        .indexed(self.index.clone());
        let mut flipped = Vec::with_capacity(records.len());
        for (own, ops) in records {
            self.ops += ops.len();
            flipped.push(fold.record(ops, &[*own]).map_err(fault)?.is_some());
        }
        let bound = bound.unwrap_or(Bound {
            bytes: NONE,
            chars: NONE,
            runs: NONE,
        });
        let folded = fold
            .finish(&bound, &mut self.next, self.version)
            .map_err(fault)?;
        self.rekeys += folded.maps.len();
        self.splits += folded.splits;
        self.documents += folded.documents;
        self.cycles += folded.cycles;
        self.climbed += folded.climbed;
        for (sum, n) in self.parts.iter_mut().zip(folded.parts) {
            *sum += n;
        }
        for chunk in folded.chunks {
            self.store.chunks.insert(chunk.inc, chunk);
        }
        for map in folded.maps {
            self.store.chunks.remove(&map.inc);
            self.maps.insert(map);
        }
        for ids in folded.ids {
            self.store.ids.insert(ids.number, ids);
        }
        self.index = folded.index;
        self.router = folded.router;
        self.version += 1;
        Ok(flipped)
    }

    fn chunks(&self) -> Vec<&Chunk> {
        self.router
            .entries()
            .iter()
            .filter_map(|entry| self.store.chunks.get(&entry.inc))
            .collect()
    }

    fn shelves(&self) -> Vec<&Ids> {
        self.index
            .shelves()
            .iter()
            .filter_map(|shelf| self.store.ids.get(&shelf.number))
            .collect()
    }

    fn render(&self) -> Out<Vec<Standing<'_>>> {
        tree::render(&self.chunks(), &self.shelves()).map_err(fault)
    }

    /// Every chunk, index chunk and the directory read back from their bytes to the same bytes.
    fn reread(&self) -> Out<()> {
        for chunk in self.chunks() {
            let bytes = chunk.encode().map_err(fault)?;
            let again = Chunk::decode_list(&bytes, chunk.inc).map_err(|error| error.to_string())?;
            if again.encode().map_err(fault)? != bytes {
                return Err(format!("chunk {} read back apart", chunk.inc));
            }
        }
        for ids in self.shelves() {
            let bytes = ids.encode().map_err(fault)?;
            if Ids::decode(&bytes, ids.number)
                .map_err(|error| format!("index chunk {}: {error}", ids.number))?
                .encode()
                .map_err(fault)?
                != bytes
            {
                return Err(format!("index chunk {} read back apart", ids.number));
            }
        }
        Ok(())
    }

    /// The router's, every chunk's and every index chunk's bytes, FNV-1a, and their sums.
    fn digest(&self, hash: &mut u32) -> Out<(usize, usize)> {
        let mut eat = |bytes: &[u8]| {
            for byte in bytes {
                *hash = (*hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193);
            }
        };
        let mut router = value::Writer::new();
        self.router.write(&mut router);
        eat(&router.finish());
        let mut directory = value::Writer::new();
        self.index.write(&mut directory).map_err(fault)?;
        eat(&directory.finish());
        let (mut chunk_bytes, mut index_bytes) = (0, 0);
        for chunk in self.chunks() {
            let bytes = chunk.encode().map_err(fault)?;
            chunk_bytes += bytes.len();
            eat(&bytes);
        }
        for ids in self.shelves() {
            let bytes = ids.encode().map_err(fault)?;
            index_bytes += bytes.len();
            eat(&bytes);
        }
        Ok((chunk_bytes, index_bytes))
    }
}

#[derive(Clone)]
pub(super) struct Rec {
    id: usize,
    writer: Writer,
    ops: Vec<Op>,
    sent: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Faults {
    dup: usize,
    lost: usize,
    extra: usize,
    misparented: usize,
    misplaced: usize,
    wrong: usize,
    flips: usize,
}

impl Faults {
    fn add(&mut self, other: &Self) {
        self.dup += other.dup;
        self.lost += other.lost;
        self.extra += other.extra;
        self.misparented += other.misparented;
        self.misplaced += other.misplaced;
        self.wrong += other.wrong;
        self.flips += other.flips;
    }

    fn kinds(&self) -> [bool; 7] {
        [
            self.dup > 0,
            self.lost > 0,
            self.extra > 0,
            self.misparented > 0,
            self.misplaced > 0,
            self.wrong > 0,
            self.flips > 0,
        ]
    }
}

/// One node as the oracle holds it: its parent, the key of its last committed placement and its
/// value.
#[derive(Clone)]
struct Held {
    parent: Option<ItemId>,
    run: Run,
    off: i64,
    value: Value,
}

#[derive(Default)]
pub(super) struct Oracle {
    nodes: HashMap<ItemId, Held>,
    children: HashMap<Option<ItemId>, HashSet<ItemId>>,
    /// Ops whose node or new parent did not stand, and moves under the node's own subtree.
    absent: usize,
    cycles: usize,
}

impl Oracle {
    fn seed(&mut self, tree: &Tree) -> Out<()> {
        for node in tree.render()? {
            self.place(
                node.item.id,
                Held {
                    parent: node.parent,
                    run: Run::clone(&node.key.run),
                    off: node.key.off,
                    value: node.item.value.clone(),
                },
            );
        }
        Ok(())
    }

    fn place(&mut self, id: ItemId, held: Held) {
        if let Some(old) = self.nodes.get(&id)
            && let Some(siblings) = self.children.get_mut(&old.parent)
        {
            siblings.remove(&id);
        }
        self.children.entry(held.parent).or_default().insert(id);
        self.nodes.insert(id, held);
    }

    fn remove(&mut self, id: &ItemId) {
        if let Some(old) = self.nodes.remove(id)
            && let Some(siblings) = self.children.get_mut(&old.parent)
        {
            siblings.remove(id);
        }
    }

    /// `id`'s level when it and every ancestor stand.
    fn level(&self, id: &ItemId) -> Option<usize> {
        let mut at = Some(*id);
        let mut level = 0;
        while let Some(node) = at {
            at = self.nodes.get(&node)?.parent;
            level += 1;
        }
        Some(level)
    }

    fn under(&self, node: &ItemId, of: &ItemId) -> bool {
        let mut at = Some(*node);
        while let Some(id) = at {
            if id == *of {
                return true;
            }
            at = self.nodes.get(&id).and_then(|held| held.parent);
        }
        false
    }

    /// One record in commit order: whether it was undone, which no record is.
    fn record(&mut self, ops: &[Op], own: u32) -> Out<bool> {
        for op in ops {
            self.apply(op, own)?;
        }
        Ok(false)
    }

    fn apply(&mut self, op: &Op, own: u32) -> Out<()> {
        match op {
            Op::Nest {
                parent,
                spans,
                items,
            } => {
                let parent = parent
                    .map(|parent| parent.resolved(&[own]))
                    .transpose()
                    .map_err(fault)?;
                if parent.is_some_and(|parent| self.level(&parent).is_none()) {
                    self.absent += 1;
                    return Ok(());
                }
                let mut next = 0;
                for span in spans {
                    let run = resolve(&span.run, &[own]).map_err(fault)?;
                    for at in 0..span.len {
                        let Some(item) = items.get(next) else {
                            break;
                        };
                        next += 1;
                        let id = item.id.resolved(&[own]).map_err(fault)?;
                        self.place(
                            id,
                            Held {
                                parent,
                                run: Run::clone(&run),
                                off: span.off + i64::try_from(at).unwrap_or(0),
                                value: item.value.clone(),
                            },
                        );
                    }
                }
            }
            Op::Hang { id, parent, span } => {
                let id = id.resolved(&[own]).map_err(fault)?;
                let parent = parent
                    .map(|parent| parent.resolved(&[own]))
                    .transpose()
                    .map_err(fault)?;
                let Some(value) = self
                    .level(&id)
                    .and_then(|_| self.nodes.get(&id))
                    .map(|held| held.value.clone())
                else {
                    self.absent += 1;
                    return Ok(());
                };
                if let Some(to) = &parent {
                    if self.level(to).is_none() {
                        self.absent += 1;
                        return Ok(());
                    }
                    if self.under(to, &id) {
                        self.cycles += 1;
                        return Ok(());
                    }
                }
                self.place(
                    id,
                    Held {
                        parent,
                        run: resolve(&span.run, &[own]).map_err(fault)?,
                        off: span.off,
                        value,
                    },
                );
            }
            Op::Drop { id } => {
                let id = id.resolved(&[own]).map_err(fault)?;
                if self.level(&id).is_none() {
                    self.absent += 1;
                    return Ok(());
                }
                self.remove(&id);
            }
            Op::Set { id, key, value } => {
                let id = id.resolved(&[own]).map_err(fault)?;
                if self.level(&id).is_none() {
                    self.absent += 1;
                    return Ok(());
                }
                if let Some(Value::Object(object)) =
                    self.nodes.get_mut(&id).map(|held| &mut held.value)
                {
                    match value {
                        Some(value) => object.insert(key.as_str(), value.clone()),
                        None => object.remove(key),
                    };
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn check(&self, tree: &Tree) -> Out<Faults> {
        let mut faults = Faults::default();
        let mut seen = HashSet::new();
        for node in tree.render()? {
            let id = node.item.id;
            if !seen.insert(id) {
                faults.dup += 1;
                continue;
            }
            let Some(held) = self.nodes.get(&id).filter(|_| self.level(&id).is_some()) else {
                faults.extra += 1;
                continue;
            };
            if held.parent != node.parent {
                faults.misparented += 1;
            }
            let expected = tree
                .maps
                .current(
                    &Span {
                        run: Run::clone(&held.run),
                        off: held.off,
                        len: 1,
                    },
                    u32::MAX,
                    &mut sequence::chunk::ChosenSet::default(),
                )
                .map_err(fault)?;
            match expected.as_slice() {
                [only] if only.run == node.key.run && only.off == node.key.off => {}
                _ => faults.misplaced += 1,
            }
            if !same(&held.value, &node.item.value) {
                faults.wrong += 1;
            }
        }
        for id in self.nodes.keys() {
            if self.level(id).is_some() && !seen.contains(id) {
                faults.lost += 1;
            }
        }
        Ok(faults)
    }
}

pub(super) struct World {
    tree: Tree,
    writers: Writers,
    rows: Vec<Rec>,
    folded: HashSet<usize>,
    oracle: Oracle,
    at_folds: Faults,
    random: Random,
    refuse: f64,
    next_rec: usize,
    next_identity: u64,
    quiet: bool,
    applied: usize,
    flipped: usize,
    /// Nests, hangs, drops and sets folded.
    kinds: [usize; 4],
    writes: usize,
    refused: usize,
    rows_hash: u32,
}

impl World {
    fn new(tree: Tree, random: Random, refuse: f64) -> Out<Self> {
        let mut writers = Writers::default();
        writers.admit(seeder());
        let mut oracle = Oracle::default();
        oracle.seed(&tree)?;
        let next_identity = u64::try_from(oracle.nodes.len()).unwrap_or(0);
        Ok(Self {
            tree,
            writers,
            rows: Vec::new(),
            folded: HashSet::new(),
            oracle,
            at_folds: Faults::default(),
            random,
            refuse,
            next_rec: 0,
            next_identity,
            quiet: false,
            applied: 0,
            flipped: 0,
            kinds: [0; 4],
            writes: 0,
            refused: 0,
            rows_hash: 0x811c_9dc5,
        })
    }

    fn fold(&mut self) -> Out<()> {
        let rows = std::mem::take(&mut self.rows);
        let owns: Vec<u32> = rows
            .iter()
            .map(|rec| self.writers.admit(rec.writer))
            .collect();
        let mut expected = Vec::with_capacity(rows.len());
        for (rec, own) in rows.iter().zip(&owns) {
            let bytes = Row {
                ops: rec.ops.clone(),
            }
            .encode(Row::OWN, Some(rec.writer.tie()))
            .map_err(fault)?;
            if Row::decode(&bytes, Row::OWN, Some(rec.writer.tie()))
                .map_err(|error| error.to_string())?
                .encode(Row::OWN, Some(rec.writer.tie()))
                .map_err(fault)?
                != bytes
            {
                return Err("a row read back apart".to_owned());
            }
            for byte in bytes {
                self.rows_hash = (self.rows_hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
            }
            for op in &rec.ops {
                let kind = match op {
                    Op::Nest { .. } => 0,
                    Op::Hang { .. } => 1,
                    Op::Drop { .. } => 2,
                    _ => 3,
                };
                if let Some(count) = self.kinds.get_mut(kind) {
                    *count += 1;
                }
            }
            expected.push(self.oracle.record(&rec.ops, *own)?);
        }
        let records: Vec<(u32, &[Op])> = owns
            .iter()
            .copied()
            .zip(rows.iter().map(|rec| rec.ops.as_slice()))
            .collect();
        let bound = self.tree.bound;
        let flipped = self.tree.fold(&records, Some(bound))?;
        let mut faults = Faults::default();
        for (fold, oracle) in flipped.iter().zip(&expected) {
            faults.flips += usize::from(fold != oracle);
            self.flipped += usize::from(*fold);
        }
        for rec in rows {
            self.folded.insert(rec.id);
            self.applied += 1;
        }
        if !self.quiet {
            faults.add(&self.oracle.check(&self.tree)?);
        }
        self.at_folds.add(&faults);
        Ok(())
    }
}

/// A whole-tree write's nodes as an editable tree: each node's id (none for a new one), value and
/// children, and the roots.
#[derive(Clone)]
struct Drawn {
    nodes: Vec<(Option<ItemId>, Value, Vec<usize>)>,
    roots: Vec<usize>,
}

impl Drawn {
    fn new(view: &[Standing<'_>]) -> Self {
        let mut nodes: Vec<(Option<ItemId>, Value, Vec<usize>)> = Vec::with_capacity(view.len());
        let mut roots = Vec::new();
        let at: HashMap<ItemId, usize> = view
            .iter()
            .enumerate()
            .map(|(index, node)| (node.item.id, index))
            .collect();
        for (index, node) in view.iter().enumerate() {
            nodes.push((Some(node.item.id), node.item.value.clone(), Vec::new()));
            match node.parent.and_then(|parent| at.get(&parent)) {
                Some(parent) => {
                    if let Some((_, _, kids)) = nodes.get_mut(*parent) {
                        kids.push(index);
                    }
                }
                None => roots.push(index),
            }
        }
        Self { nodes, roots }
    }

    /// Every standing node, in pre-order, with its level.
    fn order(&self) -> Vec<(usize, Option<usize>, usize)> {
        let mut out = Vec::new();
        let mut stack: Vec<(usize, Option<usize>, usize)> =
            self.roots.iter().rev().map(|at| (*at, None, 1)).collect();
        while let Some((at, parent, level)) = stack.pop() {
            out.push((at, parent, level));
            if let Some((_, _, kids)) = self.nodes.get(at) {
                stack.extend(kids.iter().rev().map(|kid| (*kid, Some(at), level + 1)));
            }
        }
        out
    }

    fn siblings(&mut self, parent: Option<usize>) -> Option<&mut Vec<usize>> {
        match parent {
            None => Some(&mut self.roots),
            Some(parent) => self.nodes.get_mut(parent).map(|(_, _, kids)| kids),
        }
    }

    fn detach(&mut self, node: usize, parent: Option<usize>) -> Option<usize> {
        let siblings = self.siblings(parent)?;
        let at = siblings.iter().position(|kid| *kid == node)?;
        siblings.remove(at);
        Some(at)
    }

    fn attach(&mut self, node: usize, parent: Option<usize>, at: usize) {
        if let Some(siblings) = self.siblings(parent) {
            siblings.insert(at.min(siblings.len()), node);
        }
    }

    /// The write as an app writes it: each node in pre-order with its `_id` (none for a new one)
    /// and its parent's index in the write.
    fn written(&self) -> Vec<Value> {
        let order = self.order();
        let place: HashMap<usize, usize> = order
            .iter()
            .enumerate()
            .map(|(index, (at, _, _))| (*at, index))
            .collect();
        order
            .iter()
            .filter_map(|(at, parent, _)| {
                self.nodes.get(*at).map(|(id, value, _)| {
                    let mut node = match value {
                        Value::Object(fields) => fields.clone(),
                        _ => Object::new(),
                    };
                    if let Some(id) = id {
                        node.insert("_id", Value::String(id.text()));
                    }
                    if let Some(parent) = parent.and_then(|parent| place.get(&parent)) {
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "a write's index, far below 2^53"
                        )]
                        node.insert("parent", Value::Float64(*parent as f64));
                    }
                    Value::Object(node)
                })
            })
            .collect()
    }
}

pub(super) struct Dev {
    writer: Writer,
    own: u32,
    counter: i64,
    head: Tree,
    pending: Vec<Rec>,
    offline: bool,
}

impl Dev {
    fn new(index: usize, world: &mut World) -> Self {
        let writer = writer(index);
        let own = world.writers.admit(writer);
        Self {
            writer,
            own,
            counter: 1,
            head: world.tree.clone(),
            pending: Vec::new(),
            offline: false,
        }
    }

    /// The head it last received with its pending records folded over it, as the deployment
    /// folds them.
    fn view(&self) -> Out<Tree> {
        let mut view = self.head.clone();
        let records: Vec<(u32, &[Op])> = self
            .pending
            .iter()
            .map(|rec| (self.own, rec.ops.as_slice()))
            .collect();
        view.fold(&records, None)?;
        Ok(view)
    }

    /// One whole-tree write of `edits` changes to its view: a move (to a parent outside the
    /// node's subtree), a drop of a subtree, a put, or with odds `sets` one key of a node set.
    /// With `hot`, half the moves and sets take one of the view's first four nodes in pre-order,
    /// and half the moves their new parent among them too.
    #[expect(clippy::too_many_lines, reason = "one write's edits")]
    fn write(&mut self, world: &mut World, edits: usize, hot: bool, sets: f64) -> Out<()> {
        let view = self.view()?;
        let standing = view.render()?;
        let mut drawn = Drawn::new(&standing);
        for _ in 0..edits {
            let order = drawn.order();
            let n = order.len();
            let pick = |random: &mut Random| {
                if hot && random.next() < 0.5 {
                    random.below(n.min(4))
                } else {
                    random.below(n)
                }
            };
            let set = world.random.next() < sets;
            let roll = world.random.next();
            if set && n > 0 {
                let chosen = pick(&mut world.random);
                let key = if world.random.next() < 0.5 { "a" } else { "b" };
                let value = Value::Float64(
                    PALETTE
                        .get(world.random.below(PALETTE.len()))
                        .copied()
                        .unwrap_or(0.0),
                );
                if let Some((at, _, _)) = order.get(chosen)
                    && let Some((_, Value::Object(object), _)) = drawn.nodes.get_mut(*at)
                {
                    object.insert(key, value);
                }
            } else if roll < 0.5 && n > 0 {
                let chosen = pick(&mut world.random);
                let Some((node, parent, _)) = order.get(chosen).copied() else {
                    continue;
                };
                let targets: Vec<Option<usize>> = std::iter::once(None)
                    .chain(order.iter().map(|(at, _, _)| Some(*at)))
                    .filter(|target| target.is_none_or(|t| !drawn.within(t, node)))
                    .collect();
                let to = if hot && world.random.next() < 0.5 {
                    targets
                        .get(world.random.below(targets.len().min(5)))
                        .copied()
                        .flatten()
                } else {
                    targets
                        .get(world.random.below(targets.len()))
                        .copied()
                        .flatten()
                };
                drawn.detach(node, parent);
                let room = drawn.siblings(to).map_or_default(|kids| kids.len());
                let at = world.random.below(room + 1);
                drawn.attach(node, to, at);
            } else if roll < 0.62 && n > 0 {
                let chosen = pick(&mut world.random);
                if let Some((node, parent, _)) = order.get(chosen).copied() {
                    drawn.detach(node, parent);
                }
            } else {
                let to = if n == 0 || world.random.next() < 0.2 {
                    None
                } else {
                    order.get(world.random.below(n)).map(|(at, _, _)| *at)
                };
                let identity = world.next_identity;
                world.next_identity += 1;
                drawn.nodes.push((None, valued(identity), Vec::new()));
                let node = drawn.nodes.len() - 1;
                let room = drawn.siblings(to).map_or_default(|kids| kids.len());
                let at = world.random.below(room + 1);
                drawn.attach(node, to, at);
            }
        }
        world.writes += 1;
        let author = (Author::device(Who::Index(self.own)), self.writer.tie());
        let ops = match tree::diff(
            &view.chunks(),
            &view.shelves(),
            (&drawn.written(), &Kind::Map(Vec::new())),
            author,
            &mut self.counter,
            &view.router,
            false,
        ) {
            Ok(ops) => ops,
            Err(sequence::Error::Limit(_)) => {
                world.refused += 1;
                return Ok(());
            }
            Err(error) => return Err(error.to_string()),
        };
        if ops.is_empty() {
            return Ok(());
        }
        let id = world.next_rec;
        world.next_rec += 1;
        self.pending.push(Rec {
            id,
            writer: self.writer,
            ops,
            sent: false,
        });
        Ok(())
    }

    fn send(&mut self, world: &mut World, max: usize) {
        let mut n = 0;
        let mut index = 0;
        while index < self.pending.len() {
            let Some(rec) = self.pending.get_mut(index) else {
                break;
            };
            if rec.sent {
                index += 1;
                continue;
            }
            if n >= max {
                break;
            }
            n += 1;
            if world.random.next() < world.refuse {
                self.pending.remove(index);
                continue;
            }
            rec.sent = true;
            world.rows.push(rec.clone());
            index += 1;
        }
    }

    fn sync(&mut self, world: &World) {
        self.head = world.tree.clone();
        self.pending.retain(|rec| !world.folded.contains(&rec.id));
    }
}

impl Drawn {
    /// Whether `node` stands within `of`'s subtree, `of` included.
    fn within(&self, node: usize, of: usize) -> bool {
        let mut stack = vec![of];
        while let Some(at) = stack.pop() {
            if at == node {
                return true;
            }
            if let Some((_, _, kids)) = self.nodes.get(at) {
                stack.extend(kids.iter().copied());
            }
        }
        false
    }
}

#[derive(Clone, Copy)]
pub(super) struct Config {
    pub(super) name: &'static str,
    devices: usize,
    steps: usize,
    runs: usize,
    bytes: usize,
    refuse: f64,
    seed: usize,
    hot: bool,
    multi: f64,
    sets: f64,
    levels: usize,
}

const fn config(
    name: &'static str,
    [devices, steps, runs, bytes]: [usize; 4],
    refuse: f64,
    seed: usize,
    hot: bool,
    [multi, sets]: [f64; 2],
    levels: usize,
) -> Config {
    Config {
        name,
        devices,
        steps,
        runs,
        bytes,
        refuse,
        seed,
        hot,
        multi,
        sets,
        levels,
    }
}

pub(super) const CONFIGS: [Config; 7] = [
    config(
        "single edits: 3 devices, 200 steps",
        [3, 200, 3, 96],
        0.0,
        8,
        false,
        [0.0, 0.1],
        7,
    ),
    config(
        "refusals: 4 devices, 240 steps",
        [4, 240, 3, 96],
        0.15,
        8,
        false,
        [0.0, 0.1],
        7,
    ),
    config(
        "hot family: 6 devices, 300 steps",
        [6, 300, 3, 128],
        0.05,
        10,
        true,
        [0.0, 0.1],
        7,
    ),
    config(
        "multi-edit writes: 4 devices, 300 steps",
        [4, 300, 3, 96],
        0.1,
        10,
        false,
        [0.3, 0.1],
        7,
    ),
    config(
        "deep: 5 devices, 400 steps, 3 levels",
        [5, 400, 3, 96],
        0.05,
        8,
        true,
        [0.3, 0.05],
        3,
    ),
    config(
        "bounds: 4 devices, 400 steps, runs 2 and bytes 80",
        [4, 400, 2, 80],
        0.1,
        8,
        true,
        [0.15, 0.1],
        7,
    ),
    config(
        "keys: 2 devices set the keys of one node, 300 steps",
        [2, 300, 3, 96],
        0.0,
        6,
        true,
        [0.3, 0.8],
        7,
    ),
];

struct Ran {
    world: World,
    converged: bool,
    faults: Faults,
}

fn fuzz(seed: u32, o: &Config) -> Out<Ran> {
    let bound = Bound {
        bytes: o.bytes,
        chars: NONE,
        runs: o.runs,
    };
    let mut random = Random::new(seed);
    let tree = Tree::new(o.seed, NONE, bound, o.levels, &mut random)?;
    let mut world = World::new(tree, random, o.refuse)?;
    let mut devices: Vec<Dev> = (0..o.devices)
        .map(|index| Dev::new(index + 1, &mut world))
        .collect();
    for _ in 0..o.steps {
        let which = world.random.below(devices.len());
        let Some(d) = devices.get_mut(which) else {
            continue;
        };
        let roll = world.random.next();
        if roll < 0.55 {
            let edits = if world.random.next() < o.multi {
                2 + world.random.below(2)
            } else {
                1
            };
            d.write(&mut world, edits, o.hot, o.sets)?;
        } else if roll < 0.7 {
            if !d.offline {
                let max = 1 + world.random.below(4);
                d.send(&mut world, max);
            }
        } else if roll < 0.82 {
            world.fold()?;
        } else if roll < 0.95 {
            if !d.offline {
                d.sync(&world);
            }
        } else {
            d.offline = !d.offline;
        }
    }
    for d in &mut devices {
        d.offline = false;
    }
    for _ in 0..1000 {
        if devices.iter().all(|d| d.pending.is_empty()) {
            break;
        }
        for d in &mut devices {
            d.send(&mut world, usize::MAX);
        }
        world.fold()?;
        for d in &mut devices {
            d.sync(&world);
        }
    }
    world.fold()?;
    world.tree.reread()?;
    let mut head = 0x811c_9dc5;
    world.tree.digest(&mut head)?;
    let mut converged = true;
    for d in &mut devices {
        d.sync(&world);
        let mut mirror = 0x811c_9dc5;
        d.view()?.digest(&mut mirror)?;
        converged &= d.pending.is_empty() && mirror == head;
    }
    let mut faults = world.oracle.check(&world.tree)?;
    faults.add(&world.at_folds);
    Ok(Ran {
        world,
        converged,
        faults,
    })
}

/// One line a config: its failures by kind, what it folded, reverted, flipped, re-keyed and
/// split, and a digest of every seed's final chunks, router and index, which the TypeScript port
/// must print the same.
pub(super) fn search(o: &Config, seeds: u32) -> Out<serde_json::Value> {
    let (mut failures, mut threw) = (0, 0);
    let mut first: Option<String> = None;
    let mut kinds = [0usize; 8];
    let (mut rekeys, mut splits, mut applied, mut absent) = (0, 0, 0, 0);
    let (mut writes, mut refused, mut flipped, mut cycles) = (0, 0, 0, 0);
    let mut ops = [0usize; 4];
    let (mut chunk_bytes, mut index_bytes) = (0, 0);
    let mut hash: u32 = 0x811c_9dc5;
    let mut rows_hash: u32 = 0x811c_9dc5;
    for seed in 1..=seeds {
        let ran = match fuzz(seed, o) {
            Ok(ran) => ran,
            Err(error) => {
                threw += 1;
                failures += 1;
                first.get_or_insert_with(|| format!("seed {seed}: {error}"));
                continue;
            }
        };
        let world = &ran.world;
        rekeys += world.tree.rekeys;
        splits += world.tree.splits;
        applied += world.applied;
        absent += world.oracle.absent;
        writes += world.writes;
        refused += world.refused;
        flipped += world.flipped;
        cycles += world.tree.cycles;
        for (sum, n) in ops.iter_mut().zip(world.kinds) {
            *sum += n;
        }
        for byte in world.rows_hash.to_le_bytes() {
            rows_hash = (rows_hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        let (c, i) = world.tree.digest(&mut hash)?;
        chunk_bytes += c;
        index_bytes += i;
        let mut bad = [false; 8];
        bad[0] = !ran.converged;
        for (slot, kind) in bad.iter_mut().skip(1).zip(ran.faults.kinds()) {
            *slot = kind;
        }
        if bad.iter().any(|bad| *bad) {
            failures += 1;
            first.get_or_insert_with(|| format!("seed {seed}"));
            for (count, bad) in kinds.iter_mut().zip(bad) {
                *count += usize::from(bad);
            }
        }
    }
    Ok(json!({
        "trees": o.name,
        "control": "none",
        "seeds": seeds,
        "failures": failures,
        "kinds": {
            "converged": kinds[0], "dup": kinds[1], "lost": kinds[2], "extra": kinds[3],
            "misparented": kinds[4], "misplaced": kinds[5], "wrong": kinds[6], "flips": kinds[7],
        },
        "threw": threw,
        "first": first,
        "writes": writes,
        "refusedOnAuthoring": refused,
        "appliedRecords": applied,
        "flippedRecords": flipped,
        "movesReverted": cycles,
        "ops": { "nest": ops[0], "hang": ops[1], "drop": ops[2], "set": ops[3] },
        "opsOnRetracted": absent,
        "rekeys": rekeys,
        "indexSplits": splits,
        "finalChunkBytes": chunk_bytes,
        "finalIndexBytes": index_bytes,
        "digest": format!("{hash:08x}"),
        "rowDigest": format!("{rows_hash:08x}"),
    }))
}

/// The spike's trees (arch/writers/wtree.md) with real chunks and whole-tree writes: `nodes`
/// nodes in key chunks of 100 under a 4 KB bound, 20 rounds, each round every writer writing one
/// change against one head: a move 60% (to a random parent outside the node's subtree), a put
/// 25%, a drop 10%, a set 5%. The rows fold in a shuffled commit order, one fold a round. Counted:
/// the documents each op reads (the router, the index chunks of the node and its ancestors, the
/// key chunks it leaves and enters, the maps a stale key goes through), moves reverted, records
/// flipped and the nodes an ancestor walk climbs.
#[expect(clippy::too_many_lines, reason = "one model and its counts")]
pub(super) fn cost(nodes: usize, writers: usize) -> Out<serde_json::Value> {
    let bound = Bound {
        bytes: 4096,
        chars: NONE,
        runs: Bound::RUNS,
    };
    let mut random = Random::new(11);
    let tree = Tree::new(nodes, 100, bound, 7, &mut random)?;
    let mut world = World::new(tree, random, 0.0)?;
    world.quiet = true;
    let mut devices: Vec<Dev> = (0..writers)
        .map(|index| Dev::new(index + 1, &mut world))
        .collect();
    for _ in 0..20 {
        let standing = world.tree.render()?;
        let base = Drawn::new(&standing);
        for d in &mut devices {
            let mut drawn = base.clone();
            let order = drawn.order();
            let n = order.len();
            let roll = world.random.next();
            if roll < 0.6 && n > 0 {
                if let Some((node, parent, _)) = order.get(world.random.below(n)).copied() {
                    let to = order
                        .get(world.random.below(n))
                        .map(|(at, _, _)| *at)
                        .filter(|to| !drawn.within(*to, node));
                    drawn.detach(node, parent);
                    let room = drawn.siblings(to).map_or_default(|kids| kids.len());
                    let at = world.random.below(room + 1);
                    drawn.attach(node, to, at);
                }
            } else if roll < 0.85 || n == 0 {
                let to = order
                    .get(world.random.below(n.max(1)))
                    .map(|(at, _, _)| *at);
                let identity = world.next_identity;
                world.next_identity += 1;
                drawn.nodes.push((None, valued(identity), Vec::new()));
                let node = drawn.nodes.len() - 1;
                let room = drawn.siblings(to).map_or_default(|kids| kids.len());
                let at = world.random.below(room + 1);
                drawn.attach(node, to, at);
            } else if roll < 0.95 {
                if let Some((node, parent, _)) = order.get(world.random.below(n)).copied() {
                    drawn.detach(node, parent);
                }
            } else if let Some((at, _, _)) = order.get(world.random.below(n)).copied()
                && let Some((_, Value::Object(object), _)) = drawn.nodes.get_mut(at)
            {
                object.insert("a", Value::Float64(1.5));
            }
            world.writes += 1;
            let author = (Author::device(Who::Index(d.own)), d.writer.tie());
            let ops = match tree::diff(
                &world.tree.chunks(),
                &world.tree.shelves(),
                (&drawn.written(), &Kind::Map(Vec::new())),
                author,
                &mut d.counter,
                &world.tree.router,
                false,
            ) {
                Ok(ops) => ops,
                Err(sequence::Error::Limit(_)) => {
                    world.refused += 1;
                    continue;
                }
                Err(error) => return Err(error.to_string()),
            };
            if ops.is_empty() {
                continue;
            }
            let id = world.next_rec;
            world.next_rec += 1;
            world.rows.push(Rec {
                id,
                writer: d.writer,
                ops,
                sent: true,
            });
        }
        for at in (1..world.rows.len()).rev() {
            let other = world.random.below(at + 1);
            world.rows.swap(at, other);
        }
        world.fold()?;
    }
    let faults = world.oracle.check(&world.tree)?;
    let tree = &world.tree;
    let live = tree.render()?.len();
    let mut hash = 0;
    let (chunk_bytes, index_bytes) = tree.digest(&mut hash)?;
    let moves = world.kinds[1];
    Ok(json!({
        "treecost": format!("{nodes} nodes, {writers} writers"),
        "nodes": nodes,
        "writers": writers,
        "rounds": 20,
        "writes": world.writes,
        "refusedOnAuthoring": world.refused,
        "ops": tree.ops,
        "ops by kind": { "nest": world.kinds[0], "hang": world.kinds[1], "drop": world.kinds[2], "set": world.kinds[3] },
        "docsAnOp": ratio(tree.documents, tree.ops),
        "docsAnOp by part": {
            "router": 1.0,
            "index": ratio(tree.parts[0], tree.ops),
            "chunks": ratio(tree.parts[1], tree.ops),
            "maps": ratio(tree.parts[2], tree.ops),
        },
        "movesReverted": tree.cycles,
        "moves": moves,
        "flippedRecords": world.flipped,
        "records": world.applied,
        "opsOnRetracted": world.oracle.absent,
        "climbedAnOp": ratio(tree.climbed, tree.ops),
        "duplicates": faults.dup,
        "lost": faults.lost,
        "extra": faults.extra,
        "misparented": faults.misparented,
        "misplaced": faults.misplaced,
        "wrong": faults.wrong,
        "keyChunks": tree.chunks().len(),
        "indexChunks": tree.index.shelves().len(),
        "rekeys": tree.rekeys,
        "indexSplits": tree.splits,
        "chunkBytesANode": ratio(chunk_bytes, live),
        "indexBytesANode": ratio(index_bytes, live),
        "liveNodes": live,
    }))
}

/// One whole-tree write of a one-node change, a key set (`set`) or a leaf nested under a node
/// (`nest`), against a tree of `nodes` in chunks of 100, each node's key a segment of its own with
/// `apart`: the id lookups, entry reads, reads at a place, page tree steps and ops the diff
/// counted, each by the written nodes, and the median of 9 in-process diffs.
pub(super) fn diffcost(nodes: usize, apart: bool, case: &str) -> Out<serde_json::Value> {
    let bound = Bound {
        bytes: 4096,
        chars: NONE,
        runs: Bound::RUNS,
    };
    let mut random = Random::new(11);
    let tree = Tree::seeded(nodes, 100, bound, 7, &mut random, apart)?;
    let standing = tree.render()?;
    let mut drawn = Drawn::new(&standing);
    let order = drawn.order();
    let (chosen, _, _) = order.get(order.len() / 2).copied().ok_or("a node")?;
    if case == "set" {
        if let Some((_, Value::Object(object), _)) = drawn.nodes.get_mut(chosen) {
            object.insert("a", Value::Float64(1.5));
        }
    } else {
        drawn.nodes.push((None, valued(u64::MAX >> 12), Vec::new()));
        let node = drawn.nodes.len() - 1;
        drawn.attach(node, Some(chosen), 0);
    }
    let written = drawn.written();
    let (chunks, shelves) = (tree.chunks(), tree.shelves());
    let author = (Author::device(Who::Index(1)), writer(1).tie());
    let looks = tree::looks();
    let steps = sequence::chunk::pages::steps();
    let mut counter = 1;
    let ops = tree::diff(
        &chunks,
        &shelves,
        (&written, &Kind::Map(Vec::new())),
        author,
        &mut counter,
        &tree.router,
        false,
    )
    .map_err(fault)?;
    let steps = sequence::chunk::pages::steps() - steps;
    let looked = tree::looks();
    let [finds, entries, places] = [0, 1, 2].map(|at| {
        let after = looked.get(at).copied().unwrap_or(0);
        usize::try_from(after - looks.get(at).copied().unwrap_or(0)).unwrap_or(usize::MAX)
    });
    let mut times = Vec::with_capacity(9);
    for _ in 0..9 {
        let mut counter = 1;
        let start = std::time::Instant::now();
        tree::diff(
            &chunks,
            &shelves,
            (&written, &Kind::Map(Vec::new())),
            author,
            &mut counter,
            &tree.router,
            false,
        )
        .map_err(fault)?;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    let n = written.len();
    let steps = usize::try_from(steps).unwrap_or(usize::MAX);
    Ok(json!({
        "treediff": case,
        "nodes": n,
        "apart": apart,
        "segments": chunks.iter().map(|chunk| chunk.text.segs.len()).sum::<usize>(),
        "indexChunks": shelves.len(),
        "ops": ops.len(),
        "finds": finds,
        "entryReads": entries,
        "placeReads": places,
        "steps": steps,
        "finds/node": ratio(finds, n),
        "entryReads/node": ratio(entries, n),
        "steps/node": ratio(steps, n),
        "ms": times.get(4).map(|ms| (ms * 1000.0).round() / 1000.0),
    }))
}
