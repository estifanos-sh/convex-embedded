//! Lists over the chunk core (build2.md §5, build3.md §8): a deployment folding rows of list ops
//! into a router of key chunks under an id index, and devices that author every change as a
//! whole-array write, diffed against their view (the head they last received plus their own
//! pending records) into puts, drops, moves and sets. Every item's value carries a unique
//! identity, so the oracle reads identities: each live item once, at the key of its last
//! committed placement, with its last committed value; a drop takes it out for good, and an op on
//! an item the list does not hold is no work. A reset mints every item's id again under the
//! deployment; a device's unsent write naming an id read before it is refused when replayed.
//!
//! The `key` control routes a drop, a move and a set by the key their author saw, a move as a
//! drop there and a put under a new id (build2.md §5's "key only" arm): it must fail.
//! `packages/embedded/bench/walker/chunklists.ts` is the same harness over the TypeScript core.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rustc_hash::FxHashSet;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Chunks, Content, Fold};
use sequence::chunk::items::{Ids, Index, Item, ItemId, Items};
use sequence::chunk::key::{resolve, Author, El, Inc, Run, Who};
use sequence::chunk::list::{self, Identity, Written};
use sequence::chunk::map::Maps;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text};
use sequence::chunk::writers::Writers;
use sequence::Writer;
use serde_json::json;
use value::Value;

use super::world::{fault, ratio, writer, Out, Random};

/// How the fold finds the item a drop, a move or a set names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Routing {
    Id,
    /// The control: by the key its author saw.
    Key,
}

impl Routing {
    pub(super) fn decode(flag: Option<&str>) -> Option<Self> {
        match flag {
            None => Some(Self::Id),
            Some("key") => Some(Self::Key),
            Some(_) => None,
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Id => "none",
            Self::Key => "key",
        }
    }
}

#[derive(Default)]
struct Store {
    chunks: HashMap<Inc, Chunk>,
    ids: HashMap<Inc, Ids>,
}

impl Chunks for Store {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        self.chunks
            .get(&inc)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("chunk {inc}")))
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, sequence::Error> {
        self.ids
            .get(&number)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("index chunk {number}")))
    }
}

/// The deployment's author: the seeding writer, index 0 of every dictionary.
const DEPLOYMENT: Author = Author::deployment(Who::Index(0));

fn seeder() -> Writer {
    writer(0)
}

/// An item's value: its identity, its state, padded to `pad` chars.
fn valued(identity: u64, state: u64, pad: usize) -> Value {
    let mut text = format!("{identity}.{state}");
    while text.len() < pad {
        text.push('-');
    }
    Value::String(text)
}

fn identity(value: &Value) -> Option<u64> {
    match value {
        Value::String(text) => text.split('.').next().and_then(|head| head.parse().ok()),
        _ => None,
    }
}

fn state(value: &Value) -> u64 {
    match value {
        Value::String(text) => text
            .split('.')
            .nth(1)
            .and_then(|state| state.trim_end_matches('-').parse().ok())
            .unwrap_or(0),
        _ => 0,
    }
}

fn padding(value: &Value) -> usize {
    match value {
        Value::String(text) if text.ends_with('-') => text.len(),
        _ => 0,
    }
}

/// A list on the deployment: its router, key chunks, maps and id index.
pub(super) struct List {
    router: Router,
    store: Store,
    pub(super) maps: Maps,
    index: Index,
    next: Inc,
    pub(super) version: u32,
    bound: Bound,
    routing: Routing,
    /// The deployment author's counter, which a reset's ids advance.
    reminted: i64,
    pub(super) rekeys: usize,
    pub(super) splits: usize,
    pub(super) documents: usize,
    pub(super) parts: [usize; 3],
    pub(super) ops: usize,
}

impl List {
    /// `values` in chunks of `per`, their ids the deployment's.
    pub(super) fn new(values: &[Value], per: usize, bound: Bound, routing: Routing) -> Out<Self> {
        let mut chunks = Vec::new();
        for (at, group) in values.chunks(per.max(1)).enumerate() {
            let inc = u32::try_from(at + 1).unwrap_or(u32::MAX);
            let run: Run = Rc::from([El::Inc(inc)].as_slice());
            let items = group
                .iter()
                .map(|value| Item {
                    id: ItemId {
                        author: DEPLOYMENT,
                        counter: 0,
                    },
                    value: value.clone(),
                })
                .collect();
            let keys = Text::new(vec![Seg {
                run,
                off: 0,
                len: group.len(),
                text: String::new(),
            }]);
            chunks.push(Chunk::list(inc, keys, Items { list: items }));
        }
        if chunks.is_empty() {
            chunks.push(Chunk::list(1, Text::default(), Items::default()));
        }
        let mut next = u32::try_from(chunks.len()).unwrap_or(u32::MAX);
        let mut reminted = 0;
        let (index, ids) =
            list::remint(&mut chunks, DEPLOYMENT, &mut reminted, &bound, &mut next, 0)
                .map_err(fault)?;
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
            routing,
            reminted,
            rekeys: 0,
            splits: 0,
            documents: 0,
            parts: [0; 3],
            ops: 0,
        })
    }

    /// One fold over records in commit order, each by its writer of index `own`.
    fn fold(&mut self, records: &[(u32, &Rec)], fresh: &mut i64) -> Out<()> {
        let mut fold = Fold::new(
            Content::List,
            self.router.clone(),
            &self.maps,
            &mut self.store,
        )
        .indexed(self.index.clone());
        for (own, rec) in records {
            for (op, seen) in rec.ops.iter().zip(&rec.seen) {
                self.ops += 1;
                let routed = matches!(op, Op::Drop { .. } | Op::Move { .. } | Op::Set { .. });
                if self.routing == Routing::Id || !routed {
                    fold.step(op, *own).map_err(fault)?;
                    continue;
                }
                by_key(&mut fold, op, seen.as_ref(), *own, fresh)?;
            }
        }
        let folded = fold
            .finish(&self.bound, &mut self.next, self.version)
            .map_err(fault)?;
        self.rekeys += folded.maps.len();
        self.splits += folded.splits;
        self.documents += folded.documents;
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
        Ok(())
    }

    fn chunks(&self) -> Vec<&Chunk> {
        self.router
            .entries()
            .iter()
            .filter_map(|entry| self.store.chunks.get(&entry.inc))
            .collect()
    }

    /// Every chunk in router order, as one.
    pub(super) fn head(&self) -> Chunk {
        let mut segs = Vec::new();
        let mut items = Vec::new();
        for chunk in self.chunks() {
            segs.extend(chunk.text.segs.iter().cloned());
            if let Some(held) = &chunk.items {
                items.extend(held.list.iter().cloned());
            }
        }
        Chunk::list(0, Text::new(segs), Items { list: items })
    }

    /// docs/spec/sync/reset.md, Ids
    fn reset(&mut self) -> Out<()> {
        let mut chunks: Vec<Chunk> = self.chunks().into_iter().cloned().collect();
        let (index, ids) = list::remint(
            &mut chunks,
            DEPLOYMENT,
            &mut self.reminted,
            &self.bound,
            &mut self.next,
            self.version,
        )
        .map_err(fault)?;
        for chunk in chunks {
            self.store.chunks.insert(chunk.inc, chunk);
        }
        self.store.ids.clear();
        for each in ids {
            self.store.ids.insert(each.number, each);
        }
        self.index = index;
        self.version += 1;
        Ok(())
    }

    /// The router's, the directory's, every chunk's and every index chunk's bytes, FNV-1a, for
    /// the ports to compare: the chunk bytes and the index bytes.
    pub(super) fn digest(&self, hash: &mut u32) -> Out<(usize, usize)> {
        let mut out = value::Writer::new();
        self.router.write(&mut out);
        self.index.write(&mut out);
        let mut all = out.finish();
        let (mut chunks, mut index) = (0, 0);
        for chunk in self.chunks() {
            let encoded = chunk.encode().map_err(fault)?;
            chunks += encoded.len();
            all.extend(encoded);
        }
        for shelf in &self.index.shelves {
            if let Some(ids) = self.store.ids.get(&shelf.number) {
                let encoded = ids.encode();
                index += encoded.len();
                all.extend(encoded);
            }
        }
        for byte in all {
            *hash = (*hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        Ok((chunks, index))
    }

    fn router_bytes(&self) -> usize {
        let mut out = value::Writer::new();
        self.router.write(&mut out);
        self.index.write(&mut out);
        out.finish().len()
    }
}

/// The control's fold of a drop, a move or a set: at the key its author saw.
fn by_key(fold: &mut Fold<'_>, op: &Op, seen: Option<&Span>, own: u32, fresh: &mut i64) -> Out<()> {
    let Some(seen) = seen else {
        return Ok(());
    };
    let router = fold.router().clone();
    for piece in fold.current(seen, own).map_err(fault)? {
        let Some(El::Inc(inc)) = piece.run.first() else {
            continue;
        };
        if !router.holds(*inc) {
            continue;
        }
        let chunk = fold.chunk(*inc).map_err(fault)?;
        match op {
            Op::Set { value, .. } => {
                if let Some(item) = chunk.item(&router, &piece).map_err(fault)? {
                    item.value = value.clone();
                }
            }
            Op::Move { span, .. } => {
                let Some(item) = chunk.take(&router, &piece).map_err(fault)? else {
                    continue;
                };
                for to in fold.current(span, own).map_err(fault)? {
                    let Some(El::Inc(into)) = to.run.first() else {
                        continue;
                    };
                    let id = ItemId {
                        author: Author::deployment(Who::Index(own)),
                        counter: *fresh,
                    };
                    *fresh += 1;
                    let keys = Seg {
                        run: Run::clone(&to.run),
                        off: to.off,
                        len: 1,
                        text: String::new(),
                    };
                    fold.chunk(*into)
                        .map_err(fault)?
                        .put(
                            &router,
                            keys,
                            vec![Item {
                                id,
                                value: item.value.clone(),
                            }],
                        )
                        .map_err(fault)?;
                }
            }
            _ => {
                chunk.take(&router, &piece).map_err(fault)?;
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct Rec {
    id: usize,
    writer: Writer,
    pub(super) ops: Vec<Op>,
    /// Each op's item's key as its author saw it, for the control.
    seen: Vec<Option<Span>>,
    /// The whole array it was diffed from, replayed after a reset.
    written: Vec<Written>,
    sent: bool,
}

/// What the oracle found against the head.
#[derive(Clone, Copy, Default)]
pub(super) struct Faults {
    pub(super) dup: usize,
    pub(super) lost: usize,
    pub(super) extra: usize,
    pub(super) misplaced: usize,
    pub(super) wrong: usize,
}

impl Faults {
    const fn bad(&self) -> bool {
        self.dup + self.lost + self.extra + self.misplaced + self.wrong > 0
    }

    const fn add(&mut self, other: &Self) {
        self.dup += other.dup;
        self.lost += other.lost;
        self.extra += other.extra;
        self.misplaced += other.misplaced;
        self.wrong += other.wrong;
    }
}

/// Each live identity's last committed key and value, in commit order.
#[derive(Default)]
pub(super) struct Oracle {
    alive: HashMap<u64, (Run, i64, Value)>,
    by_id: HashMap<ItemId, u64>,
    /// Ops whose item the list did not hold when they folded.
    pub(super) absent: usize,
}

impl Oracle {
    fn seed(&mut self, list: &List) {
        let head = list.head();
        for (key, item) in list::keyed(&[&head]) {
            if let Some(identity) = identity(&item.value) {
                self.alive.insert(
                    identity,
                    (Run::clone(&key.run), key.off, item.value.clone()),
                );
                self.by_id.insert(item.id, identity);
            }
        }
    }

    fn apply(&mut self, op: &Op, own: u32) {
        let live = |by_id: &HashMap<ItemId, u64>, alive: &HashMap<u64, _>, id: &ItemId| {
            by_id
                .get(&id.resolved(own))
                .copied()
                .filter(|identity| alive.contains_key(identity))
        };
        match op {
            Op::Put { spans, items } => {
                let mut items = items.iter();
                for span in spans {
                    let run = resolve(&span.run, own);
                    for at in 0..span.len {
                        let Some(item) = items.next() else {
                            break;
                        };
                        if let Some(identity) = identity(&item.value) {
                            let off = span.off + i64::try_from(at).unwrap_or(0);
                            self.alive
                                .insert(identity, (Run::clone(&run), off, item.value.clone()));
                            self.by_id.insert(item.id.resolved(own), identity);
                        }
                    }
                }
            }
            Op::Drop { id } => match live(&self.by_id, &self.alive, id) {
                Some(identity) => {
                    self.alive.remove(&identity);
                }
                None => self.absent += 1,
            },
            Op::Move { id, span } => match live(&self.by_id, &self.alive, id) {
                Some(identity) => {
                    if let Some(entry) = self.alive.get_mut(&identity) {
                        entry.0 = resolve(&span.run, own);
                        entry.1 = span.off;
                    }
                }
                None => self.absent += 1,
            },
            Op::Set { id, value } => match live(&self.by_id, &self.alive, id) {
                Some(identity) => {
                    if let Some(entry) = self.alive.get_mut(&identity) {
                        entry.2 = value.clone();
                    }
                }
                None => self.absent += 1,
            },
            Op::Insert { .. } | Op::Delete { .. } | Op::Mark { .. } => {}
        }
    }

    fn check(&self, list: &List) -> Out<Faults> {
        let head = list.head();
        let mut faults = Faults::default();
        let mut seen = HashSet::new();
        for (key, item) in list::keyed(&[&head]) {
            let Some(identity) = identity(&item.value) else {
                faults.extra += 1;
                continue;
            };
            if !seen.insert(identity) {
                faults.dup += 1;
                continue;
            }
            let Some((run, off, value)) = self.alive.get(&identity) else {
                faults.extra += 1;
                continue;
            };
            let mut read = FxHashSet::default();
            let expected = list
                .maps
                .current(
                    &Span {
                        run: Run::clone(run),
                        off: *off,
                        len: 1,
                    },
                    u32::MAX,
                    &mut read,
                )
                .map_err(fault)?;
            if expected.as_slice() != [key] {
                faults.misplaced += 1;
            }
            if *value != item.value {
                faults.wrong += 1;
            }
        }
        faults.lost = self
            .alive
            .keys()
            .filter(|identity| !seen.contains(identity))
            .count();
        Ok(faults)
    }

    /// After a reset: the head's ids are new, its keys and values unchanged.
    fn reseat(&mut self, list: &List) {
        self.by_id.clear();
        let head = list.head();
        for item in list::render(&[&head]) {
            if let Some(identity) = identity(&item.value) {
                self.by_id.insert(item.id, identity);
            }
        }
    }
}

pub(super) struct World {
    pub(super) list: List,
    writers: Writers,
    rows: Vec<Rec>,
    folded: HashSet<usize>,
    pub(super) oracle: Oracle,
    pub(super) at_folds: Faults,
    pub(super) random: Random,
    refuse: f64,
    next_rec: usize,
    next_identity: u64,
    pad: usize,
    /// The control's ids.
    fresh: i64,
    pub(super) quiet: bool,
    pub(super) applied: usize,
    pub(super) resets: usize,
    pub(super) refused_at_reset: usize,
    pub(super) stale: usize,
    /// Puts, drops, moves and sets folded.
    pub(super) kinds: [usize; 4],
    pub(super) writes: usize,
    pub(super) moved_writes: usize,
    pub(super) moves_authored: usize,
    /// Every folded row's bytes, FNV-1a, each read back to the same ops.
    pub(super) rows_hash: u32,
}

impl World {
    pub(super) fn new(
        seed: usize,
        per: usize,
        pad: usize,
        bound: Bound,
        random: Random,
        refuse: f64,
        routing: Routing,
    ) -> Out<Self> {
        let values: Vec<Value> = (0..seed)
            .map(|at| valued(u64::try_from(at).unwrap_or(0), 0, pad))
            .collect();
        let list = List::new(&values, per, bound, routing)?;
        let mut writers = Writers::default();
        writers.admit(seeder());
        let mut oracle = Oracle::default();
        oracle.seed(&list);
        Ok(Self {
            list,
            writers,
            rows: Vec::new(),
            folded: HashSet::new(),
            oracle,
            at_folds: Faults::default(),
            random,
            refuse,
            next_rec: 0,
            next_identity: u64::try_from(seed).unwrap_or(0),
            pad,
            fresh: 0,
            quiet: false,
            applied: 0,
            resets: 0,
            refused_at_reset: 0,
            stale: 0,
            kinds: [0; 4],
            writes: 0,
            moved_writes: 0,
            moves_authored: 0,
            rows_hash: 0x811c_9dc5,
        })
    }

    pub(super) fn fold(&mut self) -> Out<()> {
        let rows = std::mem::take(&mut self.rows);
        let owns: Vec<u32> = rows
            .iter()
            .map(|rec| self.writers.admit(rec.writer))
            .collect();
        for (rec, own) in rows.iter().zip(&owns) {
            let bytes = Row {
                ops: rec.ops.clone(),
            }
            .encode();
            if Row::decode(&bytes).map_err(|error| error.to_string())?.ops != rec.ops {
                return Err("a row read back apart".to_owned());
            }
            for byte in bytes {
                self.rows_hash = (self.rows_hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
            }
            for op in &rec.ops {
                self.oracle.apply(op, *own);
                let kind = match op {
                    Op::Put { .. } => 0,
                    Op::Drop { .. } => 1,
                    Op::Move { .. } => 2,
                    _ => 3,
                };
                if let Some(count) = self.kinds.get_mut(kind) {
                    *count += 1;
                }
            }
        }
        let records: Vec<(u32, &Rec)> = owns.iter().copied().zip(&rows).collect();
        self.list.fold(&records, &mut self.fresh)?;
        for rec in rows {
            self.folded.insert(rec.id);
            self.applied += 1;
        }
        if !self.quiet {
            let faults = self.oracle.check(&self.list)?;
            self.at_folds.add(&faults);
        }
        Ok(())
    }

    /// docs/spec/sync/reset.md, Ids: the rows logged fold, every id is minted again, and each
    /// device's unsent write is replayed against the reset head, refused when it names an id read
    /// before. A stale row dropping an id read before the reset is then folded, and must be no
    /// work.
    fn reset(&mut self, devices: &mut [Dev]) -> Out<()> {
        self.fold()?;
        let before = self.list.head();
        let old = list::render(&[&before]).first().map(|item| item.id);
        self.list.reset()?;
        self.oracle.reseat(&self.list);
        self.resets += 1;
        for d in devices.iter_mut() {
            d.sync(self);
            let pending = std::mem::take(&mut d.pending);
            for rec in pending {
                let view = d.view(self)?;
                let author = d.author();
                match list::diff(
                    &[&view],
                    &rec.written,
                    Identity::Id,
                    author,
                    &mut d.counter,
                    &d.router,
                ) {
                    Ok(ops) if !ops.is_empty() => {
                        let seen = seen(&view, &ops);
                        d.pending.push(Rec { ops, seen, ..rec });
                    }
                    Ok(_) => {}
                    Err(_) => self.refused_at_reset += 1,
                }
            }
        }
        if let Some(id) = old {
            let rec = Rec {
                id: self.next_rec,
                writer: seeder(),
                ops: vec![Op::Drop { id }],
                seen: vec![None],
                written: Vec::new(),
                sent: true,
            };
            self.next_rec += 1;
            self.stale += 1;
            self.rows.push(rec);
            self.fold()?;
        }
        Ok(())
    }
}

/// Each op's item's key in `view`: a drop's, a move's or a set's.
fn seen(view: &Chunk, ops: &[Op]) -> Vec<Option<Span>> {
    let keyed = list::keyed(&[view]);
    ops.iter()
        .map(|op| match op {
            Op::Drop { id } | Op::Move { id, .. } | Op::Set { id, .. } => keyed
                .iter()
                .find(|(_, item)| item.id == *id)
                .map(|(key, _)| key.clone()),
            _ => None,
        })
        .collect()
}

/// A record's op applied to a device's view in `router`'s keys, its keys translated through the
/// maps made before `upto`, its writer `own` once it has an index.
fn apply(
    view: &mut Chunk,
    router: &Router,
    maps: &Maps,
    upto: u32,
    own: Option<u32>,
    op: &Op,
) -> Out<()> {
    let named = |span: &Span| Span {
        run: own.map_or_else(|| Run::clone(&span.run), |own| resolve(&span.run, own)),
        off: span.off,
        len: span.len,
    };
    let id_of = |id: &ItemId| own.map_or(*id, |own| id.resolved(own));
    let mut read = FxHashSet::default();
    let find = |view: &Chunk, id: ItemId| {
        list::keyed(&[view])
            .into_iter()
            .find(|(_, item)| item.id == id)
            .map(|(key, _)| key)
    };
    match op {
        Op::Put { spans, items } => {
            let mut items = items.iter();
            for span in spans {
                for piece in maps.current(&named(span), upto, &mut read).map_err(fault)? {
                    let placed: Vec<Item> = items
                        .by_ref()
                        .take(piece.len)
                        .map(|item| Item {
                            id: id_of(&item.id),
                            value: item.value.clone(),
                        })
                        .collect();
                    let keys = Seg {
                        run: piece.run,
                        off: piece.off,
                        len: piece.len,
                        text: String::new(),
                    };
                    view.put(router, keys, placed).map_err(fault)?;
                }
            }
        }
        Op::Drop { id } => {
            if let Some(key) = find(view, id_of(id)) {
                view.take(router, &key).map_err(fault)?;
            }
        }
        Op::Move { id, span } => {
            if let Some(key) = find(view, id_of(id)) {
                let to = maps.current(&named(span), upto, &mut read).map_err(fault)?;
                let [to] = to.as_slice() else {
                    return Err("a move's key, translated, is not one key".to_owned());
                };
                if view.text.held(router, to).map_err(fault)?.pieces.is_empty() {
                    if let Some(item) = view.take(router, &key).map_err(fault)? {
                        let keys = Seg {
                            run: Run::clone(&to.run),
                            off: to.off,
                            len: 1,
                            text: String::new(),
                        };
                        view.put(router, keys, vec![item]).map_err(fault)?;
                    }
                }
            }
        }
        Op::Set { id, value } => {
            if let Some(key) = find(view, id_of(id)) {
                if let Some(item) = view.item(router, &key).map_err(fault)? {
                    item.value = value.clone();
                }
            }
        }
        Op::Insert { .. } | Op::Delete { .. } | Op::Mark { .. } => {
            return Err("a text op in a list".to_owned());
        }
    }
    Ok(())
}

pub(super) struct Dev {
    writer: Writer,
    index: Option<u32>,
    counter: i64,
    head: Chunk,
    router: Router,
    since: u32,
    pub(super) pending: Vec<Rec>,
    pub(super) offline: bool,
}

impl Dev {
    pub(super) fn new(index: usize, world: &World) -> Self {
        Self {
            writer: writer(index),
            index: None,
            counter: 1,
            head: world.list.head(),
            router: world.list.router.clone(),
            since: world.list.version,
            pending: Vec::new(),
            offline: false,
        }
    }

    const fn author(&self) -> Author {
        Author::device(match self.index {
            Some(index) => Who::Index(index),
            None => Who::Own,
        })
    }

    pub(super) fn view(&self, world: &World) -> Out<Chunk> {
        let mut view = self.head.clone();
        for rec in &self.pending {
            for op in &rec.ops {
                apply(
                    &mut view,
                    &self.router,
                    &world.list.maps,
                    self.since,
                    self.index,
                    op,
                )?;
            }
        }
        Ok(view)
    }

    /// One whole-array write: `edits` changes to its view's items (a move, a drop, a put or a
    /// set), diffed against the view. With `hot`, half the moves take the view's first item.
    pub(super) fn write(&mut self, world: &mut World, edits: usize, hot: bool) -> Out<()> {
        let view = self.view(world)?;
        let mut written: Vec<Written> = list::render(&[&view])
            .into_iter()
            .map(|item| Written {
                id: Some(item.id),
                value: item.value.clone(),
            })
            .collect();
        let mut moved = false;
        for _ in 0..edits {
            let n = written.len();
            let roll = world.random.next();
            if roll < 0.45 && n > 0 {
                let from = if hot && world.random.next() < 0.5 {
                    0
                } else {
                    world.random.below(n)
                };
                let to = world.random.below(n);
                let item = written.remove(from);
                written.insert(to.min(written.len()), item);
                moved |= from != to;
            } else if roll < 0.6 && n > 0 {
                written.remove(world.random.below(n));
            } else if roll < 0.85 || n == 0 {
                let at = world.random.below(n + 1);
                let identity = world.next_identity;
                world.next_identity += 1;
                written.insert(
                    at,
                    Written {
                        id: None,
                        value: valued(identity, 0, world.pad),
                    },
                );
            } else {
                let at = world.random.below(n);
                if let Some(each) = written.get_mut(at) {
                    let identity = identity(&each.value).unwrap_or(0);
                    each.value = valued(identity, state(&each.value) + 1, padding(&each.value));
                }
            }
        }
        let author = self.author();
        let ops = list::diff(
            &[&view],
            &written,
            Identity::Id,
            author,
            &mut self.counter,
            &self.router,
        )
        .map_err(fault)?;
        world.writes += 1;
        if edits == 1 && moved {
            world.moved_writes += 1;
            world.moves_authored += ops
                .iter()
                .filter(|op| matches!(op, Op::Move { .. }))
                .count();
        }
        if ops.is_empty() {
            return Ok(());
        }
        let seen = seen(&view, &ops);
        let id = world.next_rec;
        world.next_rec += 1;
        self.pending.push(Rec {
            id,
            writer: self.writer,
            ops,
            seen,
            written,
            sent: false,
        });
        Ok(())
    }

    pub(super) fn send(&mut self, world: &mut World, max: usize) {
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

    pub(super) fn sync(&mut self, world: &World) {
        self.head = world.list.head();
        self.router = world.list.router.clone();
        self.since = world.list.version;
        if self.index.is_none() {
            self.index = world.writers.get(&self.writer);
        }
        self.pending.retain(|rec| !world.folded.contains(&rec.id));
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
    reset: f64,
    multi: f64,
}

const NONE: usize = usize::MAX;

#[expect(
    clippy::too_many_arguments,
    reason = "one row of the lists' config table"
)]
const fn config(
    name: &'static str,
    devices: usize,
    steps: usize,
    runs: usize,
    bytes: usize,
    refuse: f64,
    seed: usize,
    hot: bool,
    reset: f64,
    multi: f64,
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
        reset,
        multi,
    }
}

pub(super) const CONFIGS: [Config; 8] = [
    config(
        "single edits: 3 devices, 200 steps",
        3,
        200,
        3,
        96,
        0.0,
        6,
        false,
        0.0,
        0.0,
    ),
    config(
        "refusals: 4 devices, 240 steps",
        4,
        240,
        3,
        96,
        0.15,
        6,
        false,
        0.0,
        0.0,
    ),
    config(
        "hot item: 6 devices, 300 steps",
        6,
        300,
        3,
        128,
        0.05,
        8,
        true,
        0.0,
        0.0,
    ),
    config(
        "multi-edit writes: 4 devices, 300 steps",
        4,
        300,
        3,
        96,
        0.1,
        8,
        false,
        0.0,
        0.3,
    ),
    config(
        "size bound only: 4 devices, 400 steps, bytes 64",
        4,
        400,
        NONE,
        64,
        0.1,
        4,
        false,
        0.0,
        0.15,
    ),
    config(
        "run bound only: 4 devices, 400 steps, runs 2",
        4,
        400,
        2,
        NONE,
        0.1,
        4,
        false,
        0.0,
        0.15,
    ),
    config(
        "deep: 5 devices, 600 steps, runs 2 and bytes 80",
        5,
        600,
        2,
        80,
        0.1,
        4,
        true,
        0.0,
        0.15,
    ),
    config(
        "resets: 4 devices, 400 steps",
        4,
        400,
        3,
        96,
        0.1,
        6,
        false,
        0.01,
        0.15,
    ),
];

pub(super) struct Ran {
    world: World,
    converged: bool,
    faults: Faults,
}

fn fuzz(seed: u32, o: &Config, routing: Routing) -> Out<Ran> {
    let bound = Bound {
        bytes: o.bytes,
        chars: NONE,
        runs: o.runs,
    };
    let mut world = World::new(o.seed, NONE, 0, bound, Random::new(seed), o.refuse, routing)?;
    let mut devices: Vec<Dev> = (0..o.devices)
        .map(|index| Dev::new(index + 1, &world))
        .collect();
    for _ in 0..o.steps {
        if world.random.next() < o.reset {
            world.reset(&mut devices)?;
            continue;
        }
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
            d.write(&mut world, edits, o.hot)?;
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
    let head = world.list.head().encode().map_err(fault)?;
    let mut converged = true;
    for d in &mut devices {
        d.sync(&world);
        converged &= d.pending.is_empty() && d.view(&world)?.encode().map_err(fault)? == head;
    }
    let mut faults = world.oracle.check(&world.list)?;
    faults.add(&world.at_folds);
    Ok(Ran {
        world,
        converged,
        faults,
    })
}

/// One line a config: its failures by kind, what it folded, re-keyed and split, and a digest of
/// every seed's final chunks, router and index, which the TypeScript port must print the same.
pub(super) fn search(o: &Config, seeds: u32, routing: Routing) -> Out<serde_json::Value> {
    let (mut failures, mut threw) = (0, 0);
    let mut first: Option<String> = None;
    let mut kinds = [0usize; 6];
    let (mut rekeys, mut splits, mut applied, mut absent) = (0, 0, 0, 0);
    let (mut resets, mut refused, mut stale, mut writes) = (0, 0, 0, 0);
    let (mut moved, mut authored) = (0, 0);
    let mut ops = [0usize; 4];
    let (mut chunk_bytes, mut index_bytes) = (0, 0);
    let mut hash: u32 = 0x811c_9dc5;
    let mut rows_hash: u32 = 0x811c_9dc5;
    for seed in 1..=seeds {
        let ran = match fuzz(seed, o, routing) {
            Ok(ran) => ran,
            Err(error) => {
                threw += 1;
                failures += 1;
                first.get_or_insert_with(|| format!("seed {seed}: {error}"));
                continue;
            }
        };
        let world = &ran.world;
        rekeys += world.list.rekeys;
        splits += world.list.splits;
        applied += world.applied;
        absent += world.oracle.absent;
        resets += world.resets;
        refused += world.refused_at_reset;
        stale += world.stale;
        writes += world.writes;
        moved += world.moved_writes;
        authored += world.moves_authored;
        for (sum, n) in ops.iter_mut().zip(world.kinds) {
            *sum += n;
        }
        for byte in world.rows_hash.to_le_bytes() {
            rows_hash = (rows_hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        let (c, i) = world.list.digest(&mut hash)?;
        chunk_bytes += c;
        index_bytes += i;
        let f = ran.faults;
        let bad = [
            !ran.converged,
            f.dup > 0,
            f.lost > 0,
            f.extra > 0,
            f.misplaced > 0,
            f.wrong > 0,
        ];
        if bad.iter().any(|bad| *bad) || f.bad() {
            failures += 1;
            first.get_or_insert_with(|| format!("seed {seed}"));
            for (count, bad) in kinds.iter_mut().zip(bad) {
                *count += usize::from(bad);
            }
        }
    }
    Ok(json!({
        "lists": o.name,
        "control": routing.name(),
        "seeds": seeds,
        "failures": failures,
        "kinds": {
            "converged": kinds[0], "dup": kinds[1], "lost": kinds[2], "extra": kinds[3],
            "misplaced": kinds[4], "wrong": kinds[5],
        },
        "threw": threw,
        "first": first,
        "writes": writes,
        "appliedRecords": applied,
        "ops": { "put": ops[0], "drop": ops[1], "move": ops[2], "set": ops[3] },
        "opsOnAbsentItems": absent,
        "movesAMoveWrite": ratio(authored, moved),
        "rekeys": rekeys,
        "indexSplits": splits,
        "resets": resets,
        "refusedAtReset": refused,
        "staleRowsAfterReset": stale,
        "finalChunkBytes": chunk_bytes,
        "finalIndexBytes": index_bytes,
        "digest": format!("{hash:08x}"),
        "rowDigest": format!("{rows_hash:08x}"),
    }))
}

/// build2.md §5's lists, with real chunks and whole-array writes (build3.md §8): `items0` items
/// in chunks of 100 under a 4 KB bound, 20 rounds, each round every writer writing against one
/// head: half move one hot item, the rest move another (85%) or drop it and put a new one. The
/// rows fold in a shuffled commit order, one fold a round. Counted: the documents each op reads
/// (the router, the index chunk, the key chunk it leaves, the key chunk it enters, the maps a
/// stale key goes through), the duplicates left, and moves a moving write.
#[expect(clippy::too_many_lines, reason = "one model and its counts")]
pub(super) fn cost(items0: usize, writers: usize) -> Out<serde_json::Value> {
    const PAD: usize = 28;
    let bound = Bound {
        bytes: 4096,
        chars: NONE,
        runs: Bound::RUNS,
    };
    let mut world = World::new(items0, 100, PAD, bound, Random::new(11), 0.0, Routing::Id)?;
    world.quiet = true;
    let mut devices: Vec<Dev> = (0..writers)
        .map(|index| Dev::new(index + 1, &world))
        .collect();
    let (mut rows, mut row_bytes, mut put_writes) = (0usize, 0usize, 0usize);
    for _ in 0..20 {
        let view = world.list.head();
        let n = list::render(&[&view]).len();
        let hot = world.random.below(n.max(1));
        for (w, d) in devices.iter_mut().enumerate() {
            d.sync(&world);
            let target = if w < writers / 2 {
                hot
            } else {
                world.random.below(n.max(1))
            };
            let base: Vec<Written> = list::render(&[&view])
                .into_iter()
                .map(|item| Written {
                    id: Some(item.id),
                    value: item.value.clone(),
                })
                .collect();
            let mut batch = Vec::new();
            if world.random.next() < 0.85 {
                let mut written = base;
                let to = world.random.below(n.max(1));
                if target < written.len() {
                    let item = written.remove(target);
                    written.insert(to.min(written.len()), item);
                }
                batch.push((written, target != to));
            } else {
                let mut dropped = base.clone();
                if target < dropped.len() {
                    dropped.remove(target);
                }
                batch.push((dropped, false));
                let mut put = base;
                let at = world.random.below(n + 1);
                let identity = world.next_identity;
                world.next_identity += 1;
                put.insert(
                    at.min(put.len()),
                    Written {
                        id: None,
                        value: valued(identity, 0, PAD),
                    },
                );
                batch.push((put, false));
                put_writes += 1;
            }
            for (written, moving) in batch {
                let author = d.author();
                let ops = list::diff(
                    &[&view],
                    &written,
                    Identity::Id,
                    author,
                    &mut d.counter,
                    &d.router,
                )
                .map_err(fault)?;
                world.writes += 1;
                if moving {
                    world.moved_writes += 1;
                    world.moves_authored += ops
                        .iter()
                        .filter(|op| matches!(op, Op::Move { .. }))
                        .count();
                }
                if ops.is_empty() {
                    continue;
                }
                rows += 1;
                row_bytes += Row { ops: ops.clone() }.encode().len();
                let id = world.next_rec;
                world.next_rec += 1;
                world.rows.push(Rec {
                    id,
                    writer: d.writer,
                    seen: vec![None; ops.len()],
                    ops,
                    written: Vec::new(),
                    sent: true,
                });
            }
        }
        for at in (1..world.rows.len()).rev() {
            let other = world.random.below(at + 1);
            world.rows.swap(at, other);
        }
        world.fold()?;
    }
    let faults = world.oracle.check(&world.list)?;
    let list = &world.list;
    let chunks = list.chunks();
    let held: usize = chunks.iter().map(|chunk| chunk.text.chars()).sum();
    let mut hash = 0;
    let (chunk_bytes, index_bytes) = list.digest(&mut hash)?;
    Ok(json!({
        "listcost": format!("{items0} items, {writers} writers"),
        "items": items0,
        "writers": writers,
        "rounds": 20,
        "writes": world.writes,
        "putWrites": put_writes,
        "ops": list.ops,
        "ops by kind": { "put": world.kinds[0], "drop": world.kinds[1], "move": world.kinds[2], "set": world.kinds[3] },
        "opsOnAbsentItems": world.oracle.absent,
        "docsAnOp": ratio(list.documents, list.ops),
        "docsAnOp by part": {
            "router": 1.0,
            "index": ratio(list.parts[0], list.ops),
            "chunks": ratio(list.parts[1], list.ops),
            "maps": ratio(list.parts[2], list.ops),
        },
        "movesAMoveWrite": ratio(world.moves_authored, world.moved_writes),
        "duplicates": faults.dup,
        "lost": faults.lost,
        "extra": faults.extra,
        "misplaced": faults.misplaced,
        "wrong": faults.wrong,
        "keyChunks": chunks.len(),
        "indexChunks": list.index.shelves.len(),
        "rekeys": list.rekeys,
        "indexSplits": list.splits,
        "rowBytesARow": ratio(row_bytes, rows),
        "routerAndDirectoryBytes": list.router_bytes(),
        "chunkBytesAnItem": ratio(chunk_bytes, held),
        "indexBytesAnItem": ratio(index_bytes, held),
        "liveItems": held,
    }))
}
