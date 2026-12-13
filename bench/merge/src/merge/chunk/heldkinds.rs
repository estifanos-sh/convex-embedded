//! Lane 7's held gates for every kind (`storage::held::Containers`): offline whole-value writes
//! held as pending records over each container's head, a deployment folding a call of them every
//! 512 under the bound (its chunks re-keyed), each answer installed as a clean jump, and the
//! field read back from its store after a reopen, at N and 10N. A text, a rich text and a list
//! of values write one item put or dropped at a random place, a tree a node nested at a random
//! place or a leaf dropped, a map one key's count moved, a set one member added or removed and
//! a count the sum of the items.

use remote::held::{
    Admission, Answer, Chunks, Code, Delivery, Fields, Held, Marker, Page, Settled, Shape, Status,
    Transition, Verdict, Version,
};
use sequence::Kind;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Chunks as _, Content, Edited, Fold, Split};
use sequence::chunk::items::Ids;
use sequence::chunk::key::{Inc, Tie};
use sequence::chunk::keyed::Slots;
use sequence::chunk::rank::Rank;
use sequence::chunk::values::Values;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use storage::held::{Containers, Doc, Docs, Dot, Field, Head, Mutation};
use storage::{EmbeddedStore, FieldAt};
use value::{Object, Writer as Bytes};

use super::world::{Out, Random, ratio, writer};

const BOUND: Bound = Bound {
    bytes: 4096,
    chars: usize::MAX,
    runs: Bound::RUNS,
};

const OWN: u32 = 1;

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
fn held(error: storage::StorageError) -> String {
    error.to_string()
}

/// `counters` of `name` minted and carried in one call, as the driver's dispatch mints and flies a
/// push's records (docs/spec/sync/link.yaml, Called).
fn flown(
    device: &mut Held,
    fields: &mut Fields,
    name: &str,
    counters: &[i64],
) -> Result<remote::held::Call, String> {
    let mut fence = false;
    let mut cursor = None;
    for counter in counters {
        let (_, _, minted) = device
            .minted(fields, name, *counter, &mut cursor)
            .map_err(|e| e.to_string())?;
        fence |= minted;
    }
    let entries: Vec<(String, i64)> = counters
        .iter()
        .map(|counter| (name.to_owned(), *counter))
        .collect();
    device
        .fly(fields, &entries, fence)
        .map_err(|e| e.to_string())
}

/// The heads a fold answered, and every record it refused.
type Refusals = (Vec<(Vec<String>, Head)>, BTreeSet<i64>);

/// The deployment's copy of the field: each container's docs, folded under the bound.
pub(super) struct Hosted {
    kind: Kind,
    addresses: Vec<Vec<String>>,
    contents: Vec<Content>,
    kinds: Vec<Kind>,
    docs: Vec<Docs>,
    next: Inc,
    version: u32,
    pub(super) rekeys: usize,
    /// The bytes of every chunk, ids and slots document the deployment answered, which a device
    /// decodes from the answer (`remote/src/held.rs`, `land`).
    pub(super) answered: u64,
    /// The tie the field's dictionary gives each writer's index, its first state's adoption at
    /// index 0, which admission holds every place to ([`untied`]); none checks no tie.
    ties: Option<BTreeMap<u32, Tie>>,
    /// The digest of the value its first state was born from: the seed's it was built from, the
    /// one a device seeded from the same value holds (docs/spec/fields/log.yaml, Unlanded).
    seed: u128,
}

impl Hosted {
    /// The deployment holding `field`'s head, its counter past every number the head's
    /// documents hold, as the field's first state counts (docs/spec/fields/merge.yaml, Born).
    pub(super) fn new(field: &Containers) -> Self {
        let next = field
            .containers
            .values()
            .map(|held| &held.head)
            .flat_map(|docs| {
                docs.router
                    .entries()
                    .iter()
                    .map(|entry| entry.inc)
                    .chain(docs.index.shelves().iter().map(|shelf| shelf.number))
                    .chain(docs.directory.shelves().iter().map(|shelf| shelf.number))
                    .chain(docs.valued.shelves.iter().map(|shelf| shelf.number))
            })
            .max()
            .unwrap_or(0);
        Self {
            kind: field.kind.clone(),
            addresses: field
                .containers
                .values()
                .map(|held| held.address.clone())
                .collect(),
            contents: field.containers.values().map(|held| held.content).collect(),
            kinds: field
                .containers
                .values()
                .map(|held| held.kind.clone())
                .collect(),
            docs: field
                .containers
                .values()
                .map(|held| held.head.clone())
                .collect(),
            next,
            version: 0,
            rekeys: 0,
            answered: 0,
            ties: None,
            seed: field.origin.map_or_default(|origin| origin.digest),
        }
    }

    /// The field's dictionary gives `index` to the writer of tie `tie`.
    fn name(&mut self, index: u32, tie: Tie) {
        self.ties.get_or_insert_default().insert(index, tie);
    }

    /// Folds `records`, each by its writer's index in commit order, and answers what each
    /// container replaced.
    pub(super) fn fold(
        &mut self,
        records: &[(u32, i64, Vec<Edited>)],
    ) -> Out<Vec<(Vec<String>, Head)>> {
        self.framed(records, &[])
    }

    /// [`Hosted::fold`], each record ranked by its frame as its push states it, `ranks` beside
    /// `records`, as the deployment folds a session's pushes (docs/spec/fields/conflicts.yaml,
    /// Framed); a record with none folds unframed.
    pub(super) fn framed(
        &mut self,
        records: &[(u32, i64, Vec<Edited>)],
        ranks: &[Option<Rank>],
    ) -> Out<Vec<(Vec<String>, Head)>> {
        Ok(self.folded(records, ranks, None)?.0)
    }

    /// [`Hosted::fold`] of a call whose record `forced` breaks an invariant in its fold, which the
    /// deployment's isolated fold refuses `EMBEDDED_INVARIANT` unapplied
    /// (docs/spec/fields/log.yaml, Isolated), and each record its fold then refuses, a later namer
    /// of what it wrote, flipped in its turn: the heads, and every record refused.
    pub(super) fn refusing(
        &mut self,
        records: &[(u32, i64, Vec<Edited>)],
        forced: i64,
    ) -> Out<Refusals> {
        self.folded(records, &[], Some(forced))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one fold of every container, its refusals and its answer"
    )]
    fn folded(
        &mut self,
        records: &[(u32, i64, Vec<Edited>)],
        ranks: &[Option<Rank>],
        forced: Option<i64>,
    ) -> Out<Refusals> {
        self.version += 1;
        let mut heads = Vec::new();
        let mut refused = BTreeSet::new();
        refused.extend(forced);
        let records: Vec<(u32, i64, Vec<Edited>)> = records
            .iter()
            .map(|(writer, counter, edits)| {
                let edits = edits
                    .iter()
                    .map(|edited| {
                        Ok(Edited {
                            address: sequence::chunk::fold::named(&edited.address, &[*writer])
                                .map_err(|e| e.to_string())?
                                .unwrap_or_else(|| edited.address.clone()),
                            ops: edited.ops.clone(),
                        })
                    })
                    .collect::<Out<Vec<_>>>()?;
                Ok((*writer, *counter, edits))
            })
            .collect::<Out<_>>()?;
        for (_, _, edits) in &records {
            for edited in edits {
                if !self.addresses.contains(&edited.address) {
                    self.item(&edited.address)?;
                }
            }
        }
        for (at, address) in self.addresses.iter().enumerate() {
            let ops: Vec<(u32, i64, Option<Rank>, &Edited)> = records
                .iter()
                .enumerate()
                .flat_map(|(k, (writer, counter, edits))| {
                    let rank = ranks.get(k).copied().flatten();
                    edits
                        .iter()
                        .map(move |edited| (*writer, *counter, rank, edited))
                })
                .filter(|(_, _, _, edited)| edited.address == *address)
                .collect();
            if ops.is_empty() {
                continue;
            }
            let (Some(docs), Some(content), Some(kind)) = (
                self.docs.get_mut(at),
                self.contents.get(at),
                self.kinds.get(at),
            ) else {
                return Err("a container the field does not declare".to_owned());
            };
            let maps = docs.maps.clone();
            let router = docs.router.clone();
            let index = docs.index.clone();
            let directory = docs.directory.clone();
            let mut reader = docs.clone();
            let mut fold = Fold::new(*content, router, &maps, &mut reader);
            fold = match content {
                Content::List | Content::Tree => fold.indexed(index).holding(kind),
                Content::Keyed => fold.keyed(directory, kind),
                Content::Marks => fold.valued(docs.valued.clone()),
                Content::Text => fold,
            };
            for (writer, counter, rank, edited) in ops {
                if refused.contains(&counter) {
                    continue;
                }
                if forced.is_none()
                    && let Some(ties) = &self.ties
                    && let Some(why) = untied(ties, &edited.ops, writer)
                {
                    return Err(format!(
                        "an honest record refused EMBEDDED_INVARIANT: {why}"
                    ));
                }
                if forced.is_none()
                    && let Some(why) = unadmitted(&mut fold, &edited.ops, writer)?
                {
                    return Err(format!(
                        "an honest record refused EMBEDDED_INVARIANT: {why}"
                    ));
                }
                fold.ranked(rank);
                if let Some(why) = fold
                    .record(&edited.ops, &[writer])
                    .map_err(|e| e.to_string())?
                {
                    if forced.is_none() {
                        return Err(format!("an honest record refused: {why}"));
                    }
                    refused.insert(counter);
                }
            }
            let itemized = address.iter().any(|key| key.starts_with('$'));
            let mut own = last(docs);
            let next = if itemized { &mut own } else { &mut self.next };
            let mut folded = fold
                .finish(&BOUND, next, self.version)
                .map_err(|e| e.to_string())?;
            let mut entered: HashMap<Inc, Values> = folded
                .values
                .drain(..)
                .map(|values| (values.number, values))
                .collect();
            let applied = folded
                .valued
                .apply(
                    &folded.counts,
                    &mut |number| match entered.remove(&number) {
                        Some(values) => Ok(values),
                        None => reader.values(number),
                    },
                    &mut Split::Past {
                        bound: &BOUND,
                        next: if itemized { &mut own } else { &mut self.next },
                    },
                    self.version,
                )
                .map_err(|e| e.to_string())?;
            for number in &applied.dropped {
                docs.values.remove(number);
            }
            for values in entered.into_values().chain(applied.written.iter().cloned()) {
                docs.values.insert(values.number, values);
            }
            docs.valued = folded.valued.clone();
            self.rekeys += folded.maps.len();
            for map in &folded.maps {
                docs.chunks.remove(&map.inc);
                docs.maps.insert(map.clone());
            }
            for chunk in &folded.chunks {
                docs.chunks.insert(chunk.inc, chunk.clone());
            }
            for ids in &folded.ids {
                docs.ids.insert(ids.number, ids.clone());
            }
            for slots in &folded.slots {
                docs.slots.insert(slots.number, slots.clone());
            }
            docs.router = folded.router.clone();
            docs.index = folded.index.clone();
            docs.directory = folded.directory.clone();
            let mut head = Head {
                router: folded.router,
                chunks: Vec::with_capacity(folded.chunks.len()),
                ids: Vec::with_capacity(folded.ids.len()),
                slots: Vec::with_capacity(folded.slots.len()),
                index: folded.index,
                directory: folded.directory,
                maps: folded.maps,
                valued: folded.valued,
                values: Vec::with_capacity(applied.written.len()),
            };
            for values in &applied.written {
                let bytes = values.encode();
                self.answered += bytes.len() as u64;
                head.values
                    .push(Values::decode(&bytes, values.number).map_err(|e| e.to_string())?);
            }
            for chunk in &folded.chunks {
                let bytes = chunk.encode().map_err(|e| e.to_string())?;
                self.answered += bytes.len() as u64;
                head.chunks.push(
                    if matches!(content, Content::List | Content::Tree) {
                        Chunk::decode_list(&bytes, chunk.inc)
                    } else {
                        Chunk::decode(&bytes, chunk.inc)
                    }
                    .map_err(|e| e.to_string())?,
                );
            }
            for ids in &folded.ids {
                let bytes = ids.encode().map_err(|e| e.to_string())?;
                self.answered += bytes.len() as u64;
                head.ids
                    .push(Ids::decode(&bytes, ids.number).map_err(|e| e.to_string())?);
            }
            for slots in &folded.slots {
                let bytes = slots.encode();
                self.answered += bytes.len() as u64;
                head.slots
                    .push(Slots::decode(&bytes, slots.number).map_err(|e| e.to_string())?);
            }
            heads.push((address.clone(), head));
        }
        self.part();
        Ok((heads, refused))
    }

    /// An item's container at `address` as its item's Put bears it: numbered from
    /// `fold::FIRST`, as the device's is (docs/spec/fields/kinds.yaml, Composed).
    fn item(&mut self, address: &[String]) -> Out<()> {
        let mut at = &self.kind;
        for key in address {
            at = match at {
                Kind::List(item) | Kind::Tree(item) if key.starts_with('$') => item,
                Kind::Map(fields) => fields
                    .iter()
                    .find_map(|(name, inner)| (name == key).then_some(inner))
                    .ok_or("an item container the kind does not declare")?,
                _ => return Err("an item container the kind does not declare".to_owned()),
            };
        }
        let kind = at.clone();
        let content = Content::of(&kind).map_err(|e| e.to_string())?;
        let first = sequence::chunk::fold::FIRST;
        let mut docs = Docs {
            router: sequence::chunk::router::Router::new(vec![sequence::chunk::router::Entry {
                inc: first,
                version: 0,
                chars: 0,
            }]),
            ..Docs::default()
        };
        docs.chunks.insert(
            first,
            Chunk::new(first, sequence::chunk::text::Text::default()),
        );
        if content == Content::Marks {
            let number = first + 1;
            docs.valued = sequence::chunk::values::Valued::empty(number);
            docs.values.insert(number, Values::new(number));
        }
        self.addresses.push(address.to_vec());
        self.contents.push(content);
        self.kinds.push(kind);
        self.docs.push(docs);
        Ok(())
    }

    /// Every item container whose item its list or tree no longer holds let go.
    fn part(&mut self) {
        let mut gone: BTreeSet<usize> = self
            .addresses
            .iter()
            .enumerate()
            .filter_map(|(at, address)| {
                let place = address.iter().position(|key| key.starts_with('$'))?;
                let parent = address.get(..place)?;
                let id =
                    sequence::chunk::items::ItemId::decode(address.get(place)?.strip_prefix('$')?)?;
                let docs = self
                    .docs
                    .get(self.addresses.iter().position(|each| each == parent)?)?;
                let number = docs.index.find(&id).ok()?;
                docs.ids
                    .get(&number)
                    .and_then(|ids| ids.get(&id))
                    .is_none()
                    .then_some(at)
            })
            .collect();
        while let Some(at) = gone.pop_last() {
            self.addresses.remove(at);
            self.contents.remove(at);
            self.kinds.remove(at);
            self.docs.remove(at);
        }
    }
}

/// The last incarnation an item's container numbered, which its next split counts past.
fn last(docs: &Docs) -> Inc {
    docs.router
        .entries()
        .iter()
        .map(|entry| entry.inc)
        .chain(docs.index.shelves().iter().map(|shelf| shelf.number))
        .chain(docs.valued.shelves.iter().map(|shelf| shelf.number))
        .max()
        .unwrap_or(sequence::chunk::fold::FIRST)
}

/// What the deployment's admission of a record refuses `EMBEDDED_INVARIANT` before it folds
/// (`packages/embedded/src/component/chunked/head.ts`, `admit`): a char, item or node another
/// author minted, or one placed at a key the state holds already.
fn unadmitted(
    fold: &mut Fold<'_>,
    ops: &[sequence::chunk::op::Op],
    writer: u32,
) -> Out<Option<&'static str>> {
    use sequence::chunk::key::{Author, Key, Who, author};
    use sequence::chunk::op::Op;
    let own = Author::device(Who::Index(writer));
    let mine =
        |held: Option<Author>| held.and_then(|held| held.resolved(&[writer]).ok()) == Some(own);
    for op in ops {
        let (spans, items) = match op {
            Op::Insert { spans, .. } => (spans, None),
            Op::Put { spans, items } | Op::Nest { spans, items, .. } => (spans, Some(items)),
            _ => continue,
        };
        if spans.iter().any(|span| !mine(author(&span.run))) {
            return Ok(Some("a place another author minted"));
        }
        if items.is_some_and(|items| items.iter().any(|item| !mine(Some(item.id.author)))) {
            return Ok(Some("an item another author minted"));
        }
        for span in spans {
            let mut pieces = Vec::new();
            fold.current(span, &[writer], &mut pieces)
                .map_err(|e| e.to_string())?;
            let router = fold.router().clone();
            for piece in pieces {
                let key = Key::char(&piece.run, piece.off);
                let inc = key.inc().ok_or("a piece with no incarnation")?;
                let text = &fold.chunk(inc).map_err(|e| e.to_string())?.text;
                let at = text.upper(&router, &key).map_err(|e| e.to_string())?;
                let end = piece.off + i64::try_from(piece.len).unwrap_or(i64::MAX);
                let holds = |seg: Option<&sequence::chunk::text::Seg>, from: bool| {
                    seg.is_some_and(|seg| {
                        *seg.run == *piece.run
                            && if from {
                                piece.off >= seg.off && piece.off < seg.end()
                            } else {
                                seg.off > piece.off && seg.off < end
                            }
                    })
                };
                if holds(at.checked_sub(1).and_then(|at| text.segs.get(at)), true)
                    || holds(text.segs.get(at), false)
                {
                    return Ok(Some("a place the state holds"));
                }
            }
        }
    }
    Ok(None)
}

/// What the deployment's admission of a record refuses `EMBEDDED_INVARIANT` for its ties
/// (`packages/embedded/src/component/chunked/field.ts`, `tied`): a place under a writer's index
/// whose tie is not the one the field's dictionary gives it, the pusher's own at its own index, a
/// place under another index spelling the pusher's tie, or an index the dictionary gives no one.
fn untied(
    ties: &BTreeMap<u32, Tie>,
    ops: &[sequence::chunk::op::Op],
    writer: u32,
) -> Option<String> {
    use sequence::chunk::key::Who;
    let own = ties.get(&writer);
    let mut unnamed = false;
    for el in ops
        .iter()
        .flat_map(sequence::chunk::op::Op::spans)
        .flat_map(|span| span.run.iter())
    {
        let (Some(author), Some(spelled)) = (el.author(), el.tie()) else {
            continue;
        };
        let Who::Index(index) = author.who() else {
            continue;
        };
        match ties.get(&index) {
            None => unnamed = true,
            Some(held) if *held != spelled || (index != writer && Some(held) == own) => {
                return Some(format!(
                    "index {index} spells tie {spelled:016x}, held {held:016x}"
                ));
            }
            Some(_) => {}
        }
    }
    unnamed.then(|| "a place under an index the dictionary gives no writer".to_owned())
}

/// The field's value of `name` after `edits` of its items, one char or number each.
fn valued(name: &str, items: &[i64]) -> value::Value {
    let text = || {
        items
            .iter()
            .map(|item| char::from(b'a' + u8::try_from(item.rem_euclid(26)).unwrap_or(0)))
            .collect::<String>()
    };
    match name {
        "rich" => {
            let mut object = Object::with_capacity(2);
            object.insert("marks", value::Value::Array(Vec::new()));
            object.insert("text", value::Value::String(text()));
            value::Value::Object(object)
        }
        "list" => value::Value::Array(
            items
                .iter()
                .map(|item| value::Value::Int64(*item))
                .collect(),
        ),
        "map" => {
            let mut counts = std::collections::BTreeMap::new();
            for item in items {
                *counts
                    .entry(format!("k{:03}", item.rem_euclid(1000)))
                    .or_insert(0_i64) += 1;
            }
            let mut object = Object::with_capacity(counts.len());
            for (key, count) in counts {
                object.insert(key.as_str(), value::Value::Int64(count));
            }
            value::Value::Object(object)
        }
        "set" => value::Value::Array(
            items
                .iter()
                .map(|item| format!("m{:03}", item.rem_euclid(1000)))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(value::Value::String)
                .collect(),
        ),
        "count" => value::Value::Float64(
            items
                .iter()
                .map(|item| f64::from(i32::try_from(*item).unwrap_or(0)))
                .sum(),
        ),
        _ => value::Value::String(text()),
    }
}

/// A value with every `_id` aside: a tree's own nodes' ids name the writer's index only once
/// the field's dictionary gave it one.
fn unnamed(value: &value::Value) -> value::Value {
    match value {
        value::Value::Array(items) => value::Value::Array(items.iter().map(unnamed).collect()),
        value::Value::Object(fields) => {
            let mut out = Object::with_capacity(fields.len());
            for (key, held) in fields.iter() {
                if key != "_id" {
                    out.insert(key, unnamed(held));
                }
            }
            value::Value::Object(out)
        }
        other => other.clone(),
    }
}

fn children(node: &mut value::Value) -> Option<&mut Vec<value::Value>> {
    let value::Value::Object(fields) = node else {
        return None;
    };
    match fields.get_mut("children") {
        Some(value::Value::Array(children)) => Some(children),
        _ => None,
    }
}

/// The tree `roots` with one node nested at a random place, a root or a root's child, or every
/// fifth write a leaf dropped: the value the device writes, each held node keeping its `_id`.
fn treed(random: &mut Random, roots: &value::Value, index: usize) -> value::Value {
    let mut roots = match roots {
        value::Value::Array(roots) => roots.clone(),
        _ => Vec::new(),
    };
    if index % 5 == 4 && !roots.is_empty() {
        let at = random.below(roots.len());
        let under = roots.get_mut(at).and_then(children);
        match under {
            Some(under) if !under.is_empty() => {
                let child = random.below(under.len());
                under.remove(child);
            }
            _ => {
                roots.remove(at);
            }
        }
        return value::Value::Array(roots);
    }
    let mut node = Object::with_capacity(2);
    node.insert("children", value::Value::Array(Vec::new()));
    node.insert(
        "v",
        value::Value::Int64(i64::try_from(random.below(1000)).unwrap_or(0)),
    );
    let node = value::Value::Object(node);
    let place = random.below(roots.len() + 1);
    match roots.get_mut(place).and_then(children) {
        Some(under) if random.below(2) == 0 => {
            let at = random.below(under.len() + 1);
            under.insert(at, node);
        }
        _ => roots.insert(place, node),
    }
    value::Value::Array(roots)
}

fn kind_of(name: &str) -> Kind {
    match name {
        "rich" => Kind::Rich,
        "list" => Kind::List(Box::new(Kind::Value)),
        "tree" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        "map" => Kind::Map(Vec::new()),
        "set" => Kind::Set,
        "count" => Kind::Count,
        _ => Kind::Text,
    }
}

/// Every record's counter and ops, in counter order.
fn pending(field: &Containers) -> Vec<(i64, Vec<Edited>)> {
    field
        .records
        .values()
        .map(|record| (record.counter, record.edits.clone()))
        .collect()
}

/// Write `index` of a field of kind `name`: a tree's grown from the value `last` read back, any
/// other kind's from `items`, one inserted or every fifth removed.
fn next(
    name: &str,
    random: &mut Random,
    items: &mut Vec<i64>,
    last: &value::Value,
    index: usize,
) -> value::Value {
    if name == "tree" {
        return crate::nested::flat(&treed(random, &crate::nested::nested(last), index));
    }
    let place = random.below(items.len() + 1);
    if index % 5 == 4 && place > 0 {
        items.remove(place - 1);
    } else {
        items.insert(place, i64::try_from(random.below(1000)).unwrap_or(0));
    }
    valued(name, items)
}

/// An [`alone`] row's N and its call period: a tree's write diffs every node, twice where the row
/// counts its diff apart, so its rows run at 300 and 3000 writes with a call every 256; every
/// other kind's at 1000 and 10 000, a call every 512.
fn lone(name: &str) -> (usize, usize) {
    if name == "tree" {
        (300, 256)
    } else {
        (1000, 512)
    }
}

/// The keystrokes a [`crowd`] or [`shared`] row of kind `name` types: 1000, and a second size that
/// re-keys the field's chunks again and again; a tree's smaller, for its every write diffs every
/// node. Neither row's verdict is a growth, so the second size need not be ten times the first.
fn typed(name: &str) -> [usize; 2] {
    if name == "tree" {
        [1000, 2000]
    } else {
        [1000, 3000]
    }
}

/// A field of kind `name` held in a store through `writes` offline writes, flushed every 64,
/// with a call of `period / 8` folded by the deployment every `period` and installed as a clean
/// jump; then the store closed and opened again. Red unless every jump left the value the device
/// wrote (a tree's as the device read it back, its new nodes' `_id`s minted), and the reopened
/// field reads the same value with the same records.
#[expect(
    clippy::too_many_lines,
    reason = "one row of the gate, its writes, jumps and reopen"
)]
fn row(name: &str, writes: usize, period: usize) -> Out<Value> {
    let mut random = Random::new(23);
    let dir = std::env::temp_dir().join(format!("bench-held-kinds-{name}-{writes}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let at = FieldAt::new("notes", "notes|row", name);
    let store = super::held::opened(&db)?;
    let mut field = Containers::empty(kind_of(name)).map_err(held)?;
    let mut hosted = Hosted::new(&field);
    let mut items: Vec<i64> = Vec::new();
    let mut last = field.read().map_err(held)?;
    let (mut flushes, mut records_written, mut bytes_written) = (0usize, 0usize, 0usize);
    let (mut jumps, mut jumped_wrong, mut folded) = (0usize, 0usize, 0usize);
    let (mut diff_bytes, mut write_bytes, mut fold_bytes, mut refold_bytes) =
        (0u64, 0u64, 0u64, 0u64);
    let (mut rekey_bytes, mut jump_bytes, mut lands) = (0u64, 0u64, 0usize);
    let mut landed_bytes = 0usize;
    let (mut laid_bytes, mut whole_bytes) = (0usize, 0usize);
    let mut flush = |field: &mut Containers, store: &EmbeddedStore| -> Out<()> {
        let flush = field.flush().map_err(held)?;
        flushes += 1;
        for (at, doc, _, bytes) in &flush.docs {
            match doc {
                Doc::Directory => laid_bytes += bytes.as_ref().map_or_default(Vec::len),
                Doc::Container => {
                    let mut out = Bytes::new();
                    if let Some(docs) = field.containers.get(&(*at as usize)).map(|held| &held.head)
                    {
                        docs.directory
                            .write(&mut out)
                            .map_err(|error| error.to_string())?;
                    }
                    whole_bytes += out.finish().len();
                }
                _ => {}
            }
        }
        records_written += flush.records.len();
        bytes_written += flush.head.len()
            + flush
                .docs
                .iter()
                .map(|(_, _, _, bytes)| bytes.as_ref().map_or_default(Vec::len))
                .sum::<usize>()
            + flush
                .records
                .iter()
                .map(|(_, bytes)| bytes.as_ref().map_or_default(Vec::len))
                .sum::<usize>();
        store.held().write(at, &flush).map_err(held)
    };
    for index in 0..writes {
        let written = next(name, &mut random, &mut items, &last, index);
        let version = field.sequence;
        let (refold, freshened) = crate::HEAP.measure(|| field.freshen());
        freshened.map_err(held)?;
        let (diff, diffed) = crate::HEAP.measure(|| field.diffed(&written, version, 0));
        diffed.map_err(held)?;
        let (usage, wrote) = crate::HEAP
            .measure(|| field.write(&written, version, 0, storage::held::Mutation::default()));
        wrote.map_err(held)?;
        refold_bytes += refold.allocated;
        diff_bytes += diff.allocated;
        write_bytes += refold.allocated + usage.allocated;
        fold_bytes += usage.allocated.saturating_sub(diff.allocated);
        last = if name == "tree" {
            field.read().map_err(held)?
        } else {
            written
        };
        if index % period == period - 1 {
            field.mint(period / 8);
            let sent = field.send(period / 8);
            let records: Vec<(u32, i64, Vec<Edited>)> = sent
                .iter()
                .map(|(counter, edits)| (OWN, *counter, edits.clone()))
                .collect();
            let rekeys = hosted.rekeys;
            let heads = hosted.fold(&records)?;
            let carried = carried(&heads)?;
            field.jump(heads, Some(OWN)).map_err(held)?;
            for (counter, _) in &sent {
                field.forget(Dot::own(*counter));
                folded += 1;
            }
            let (refold, freshened) = crate::HEAP.measure(|| field.freshen());
            freshened.map_err(held)?;
            if hosted.rekeys > rekeys {
                rekey_bytes += refold.allocated;
            } else {
                jump_bytes += refold.allocated;
                landed_bytes += carried;
                lands += 1;
            }
            jumps += 1;
            let now = field.read().map_err(held)?;
            if unnamed(&crate::nested::nested(&now)) != unnamed(&crate::nested::nested(&last)) {
                jumped_wrong += 1;
            }
            last = now;
        }
        if index % 64 == 63 {
            flush(&mut field, &store)?;
        }
    }
    flush(&mut field, &store)?;
    let live = field.read().map_err(held)?;
    let live_folds = (
        field.folds.records,
        field.folds.rebuilt,
        field.folds.moved,
        field.folds.spread,
    );
    store.close().map_err(held)?;
    drop(store);
    let store = super::held::opened(&db)?;
    let stored = store
        .held()
        .read(at)
        .map_err(held)?
        .ok_or("no held field stored")?;
    let (usage, opened) = crate::HEAP.measure(|| Containers::open(kind_of(name), &stored));
    let mut opened = opened.map_err(held)?;
    let reread = opened.read().map_err(held)?;
    let same = reread == live
        && reread == last
        && pending(&opened) == pending(&field)
        && (opened.own, opened.counter, opened.offs) == (field.own, field.counter, field.offs);
    let stored_bytes: usize = stored.records.iter().map(|(_, bytes)| bytes.len()).sum();
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&dir).ok();
    let per = |n: u64| ratio(usize::try_from(n).unwrap_or(usize::MAX), writes);
    Ok(json!({
        "held": "kinds",
        "kind": name,
        "writes": writes,
        "pending": field.records.len(),
        "folded": folded,
        "jumps": jumps,
        "jumpedWrong": jumped_wrong,
        "rekeys": hosted.rekeys,
        "same": same,
        "flushes": flushes,
        "recordsWritten/write": ratio(records_written, writes),
        "bytesWritten/write": ratio(bytes_written, writes),
        "directoryBytes/write": ratio(laid_bytes, writes),
        "directoryWholeEachShape/write": ratio(whole_bytes, writes),
        "folds/write": per(live_folds.0),
        "diffBytes/write": per(diff_bytes),
        "writeBytes/write": per(write_bytes),
        "foldBytes/write": per(fold_bytes),
        "refoldBytes/write": per(refold_bytes),
        "landBytes/jump": ratio(usize::try_from(jump_bytes).unwrap_or(usize::MAX), lands),
        "landedBytes/jump": ratio(landed_bytes, lands),
        "landBytes/landedByte": ratio(usize::try_from(jump_bytes).unwrap_or(usize::MAX), landed_bytes),
        "refoldBytes/rekey": ratio(usize::try_from(rekey_bytes).unwrap_or(usize::MAX), hosted.rekeys),
        "rebuilt": live_folds.1,
        "movedFolds/write": per(live_folds.2),
        "spreadFolds/write": per(live_folds.3),
        "reopenFolds/write": per(opened.folds.records),
        "storedBytes/write": ratio(stored_bytes, writes),
        "docsRead": stored.docs.len(),
        "residentBytes/write": ratio(usize::try_from(usage.live).unwrap_or(0), writes),
    }))
}

/// The encoded bytes of the documents `heads` carry: what a jump that lands them moved.
fn carried(heads: &[(Vec<String>, Head)]) -> Out<usize> {
    let mut bytes = 0;
    for (_, head) in heads {
        for chunk in &head.chunks {
            bytes += chunk.encode().map_err(|error| error.to_string())?.len();
        }
        for ids in &head.ids {
            bytes += ids.measured().map_err(|error| error.to_string())?;
        }
        for slots in &head.slots {
            bytes += slots.encode().len();
        }
    }
    Ok(bytes)
}

/// A text of kind `name` as its plain chars.
/// A typist's field as it reads it: each char, and for a list's or a tree's the item that holds it
/// as the read gave it (a node with its `_id`).
type Typed = Vec<(char, Option<value::Value>)>;

fn texted(name: &str, value: &value::Value) -> Typed {
    let first = |text: &str| text.chars().next();
    match (name, value) {
        ("rich", value::Value::Object(fields)) => match fields.get("text") {
            Some(value::Value::String(text)) => text.chars().map(|c| (c, None)).collect(),
            _ => Vec::new(),
        },
        ("list", value::Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                value::Value::String(text) => first(text).map(|c| (c, Some(item.clone()))),
                _ => None,
            })
            .collect(),
        ("tree", value::Value::Array(nodes)) => nodes
            .iter()
            .filter_map(|node| match node {
                value::Value::Object(fields) => match fields.get("c") {
                    Some(value::Value::String(text)) => {
                        first(text).map(|c| (c, Some(node.clone())))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect(),
        (_, value::Value::String(text)) => text.chars().map(|c| (c, None)).collect(),
        _ => Vec::new(),
    }
}

/// A tree typist's nodes under the `_id`s its device's view gives them now, which a node takes at
/// its write and again once the field's dictionary indexes its writer; the typist's chars stay
/// as it last read and typed them.
fn named(typed: &mut Typed, view: &Typed) {
    let nodes: rustc_hash::FxHashMap<char, &Option<value::Value>> =
        view.iter().map(|(c, node)| (*c, node)).collect();
    for (c, node) in typed.iter_mut() {
        if let Some(read) = nodes.get(c) {
            node.clone_from(read);
        }
    }
}

/// The whole value a typist writes: its chars as a text, a rich text, a list's items or a tree's
/// roots, a new one without an `_id`.
fn written(name: &str, typed: &Typed) -> value::Value {
    let text = || typed.iter().map(|(c, _)| *c).collect::<String>();
    match name {
        "rich" => {
            let mut object = Object::with_capacity(2);
            object.insert("marks", value::Value::Array(Vec::new()));
            object.insert("text", value::Value::String(text()));
            value::Value::Object(object)
        }
        "list" => value::Value::Array(
            typed
                .iter()
                .map(|(c, _)| value::Value::String(c.to_string()))
                .collect(),
        ),
        "tree" => value::Value::Array(
            typed
                .iter()
                .map(|(c, read)| {
                    read.clone().unwrap_or_else(|| {
                        let mut node = Object::with_capacity(2);
                        node.insert("c", value::Value::String(c.to_string()));
                        value::Value::Object(node)
                    })
                })
                .collect(),
        ),
        _ => value::Value::String(text()),
    }
}

/// The heads a device that landed none of `backlog` lands at once, as a chunks answer at a later
/// version carries them: each container's latest router, index and directory, each chunk its
/// router still routes to, and each index and slots doc, at its latest, and every map.
fn merged(backlog: Vec<Vec<(Vec<String>, Head)>>) -> Vec<(Vec<String>, Head)> {
    let mut out: Vec<(Vec<String>, Head)> = Vec::new();
    for heads in backlog {
        for (address, head) in heads {
            let Some((_, into)) = out.iter_mut().find(|(held, _)| *held == address) else {
                out.push((address, head));
                continue;
            };
            for chunk in head.chunks {
                into.chunks.retain(|held| held.inc != chunk.inc);
                into.chunks.push(chunk);
            }
            for ids in head.ids {
                into.ids.retain(|held| held.number != ids.number);
                into.ids.push(ids);
            }
            for slots in head.slots {
                into.slots.retain(|held| held.number != slots.number);
                into.slots.push(slots);
            }
            into.chunks
                .retain(|held| head.maps.iter().all(|map| map.inc != held.inc));
            into.maps.extend(head.maps);
            into.router = head.router;
            into.index = head.index;
            into.directory = head.directory;
        }
    }
    out
}

/// One typist of [`crowd`]: its device, its writer's index, the chars it last read and typed
/// since, the version it was handed, the heads it has yet to land, its records the deployment
/// committed that it has yet to land, and its call on the wire with the rounds before it commits.
struct Typist {
    device: Containers,
    writer: u32,
    typed: Typed,
    handed: u64,
    backlog: Vec<Vec<(Vec<String>, Head)>>,
    committed: Vec<i64>,
    flight: Option<Flight>,
}

/// A call on the wire: the rounds before it commits, and its records by writer and counter.
type Flight = (usize, Vec<(u32, i64, Vec<Edited>)>);

/// What [`crowd`] has typed: the next char's number, every char made, and every char removed.
#[derive(Default)]
struct Keystrokes {
    next: u32,
    made: std::collections::BTreeSet<char>,
    removed: std::collections::BTreeSet<char>,
}

impl Typist {
    /// Lands every head it has yet to, forgets its records they hold, and (`take`) is handed the
    /// version and reads the view.
    fn land(&mut self, name: &str, take: bool) -> Out<()> {
        if !self.backlog.is_empty() {
            let heads = merged(std::mem::take(&mut self.backlog));
            self.device.jump(heads, Some(self.writer)).map_err(held)?;

            for counter in self.committed.drain(..) {
                self.device.forget(Dot::own(counter));
            }
        }
        if take {
            self.handed = self.device.sequence;
            self.device.ack(0, self.handed);
            self.typed = texted(name, &self.device.read().map_err(held)?);
        } else if name == "tree" {
            named(
                &mut self.typed,
                &texted(name, &self.device.read().map_err(held)?),
            );
        }
        Ok(())
    }

    /// One keystroke at random: a removal of a char one time in five, else a new char, written
    /// whole against the version it was handed.
    fn keystroke(&mut self, name: &str, random: &mut Random, typing: &mut Keystrokes) -> Out<()> {
        let text = &mut self.typed;
        if random.below(5) == 0 && !text.is_empty() {
            typing
                .removed
                .insert(text.remove(random.below(text.len())).0);
        } else {
            let typed_char = char::from_u32(0x1_0000 + typing.next).ok_or("a char")?;
            typing.next += 1;
            typing.made.insert(typed_char);
            text.insert(random.below(text.len() + 1), (typed_char, None));
        }
        self.device
            .write(&written(name, text), self.handed, 0, Mutation::default())
            .map_err(held)?;
        if name == "tree" {
            named(text, &texted(name, &self.device.read().map_err(held)?));
        }
        Ok(())
    }

    /// Mints and sends every record it holds when it has no call on the wire.
    fn send(&mut self, random: &mut Random, draining: bool) {
        if self.flight.is_some() {
            return;
        }
        self.device.mint(usize::MAX);
        let writer = self.writer;
        let sent: Vec<(u32, i64, Vec<Edited>)> = self
            .device
            .send(usize::MAX)
            .into_iter()
            .map(|(counter, edits)| (writer, counter, edits))
            .collect();
        if !sent.is_empty() {
            let delay = if draining { 0 } else { random.below(3) };
            self.flight = Some((delay, sent));
        }
    }
}

/// How often [`crowd`]'s typists' calls were diffed against a base the view stood past, per
/// keystroke, the records each such base folded beside those pending at it, and the bases folded
/// again from the head rather than extended, with the records every base folded, per keystroke.
fn bases(typists: &[Typist], keystrokes: usize) -> Value {
    based(typists.iter().map(|typist| &typist.device), keystrokes)
}

/// [`bases`] over `devices`.
fn based<'a>(devices: impl Iterator<Item = &'a Containers>, keystrokes: usize) -> Value {
    let (mut calls, mut folded, mut pending, mut rebased) = (0, 0, 0, 0);
    for device in devices {
        calls += device.folds.bases;
        folded += device.folds.based;
        pending += device.folds.pending;
        rebased += device.folds.rebased;
    }
    let count = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
    json!({
        "calls": calls,
        "calls/keystroke": ratio(count(calls), keystrokes),
        "folds/call": ratio(count(folded), count(calls)),
        "pending/call": ratio(count(pending), count(calls)),
        "rebuilds/keystroke": ratio(count(rebased), keystrokes),
        "folds/keystroke": ratio(count(folded), keystrokes),
    })
}

/// `writers` devices typing one field of kind `name` as the product's devices do: each call
/// commits zero to two rounds after it was sent, one call on the wire a device, in a random order
/// among the round's; the device that sent it lands every head up to its commit with the answer
/// (its chunks in the push's answer), the others each round at random, a lagging one landing
/// every head it missed at once; and a typist is handed the version only at two landings in
/// three, writing against the older one meanwhile. Every char typed is unique: red on a
/// duplicated, resurrected or lost char, or devices that end apart.
#[expect(
    clippy::too_many_lines,
    reason = "one row of the gate, its rounds, landings and counts"
)]
fn crowd(name: &str, writers: usize, keystrokes: usize) -> Out<Value> {
    let mut random = Random::new(31);
    let mut typists = Vec::with_capacity(writers);
    for writer in (1_u32..).take(writers) {
        let mut device = Containers::empty(kind_of(name)).map_err(held)?;
        device.tie = super::world::TIE ^ u64::from(writer);
        device.ack(0, 0);
        typists.push(Typist {
            device,
            writer,
            typed: Vec::new(),
            handed: 0,
            backlog: Vec::new(),
            committed: Vec::new(),
            flight: None,
        });
    }
    let mut hosted = Hosted::new(&typists.first().ok_or("a typist")?.device);
    let mut typing = Keystrokes::default();
    let mut rounds = 0_usize;
    let mut step = 0_usize;
    loop {
        if step < keystrokes {
            let typist = typists.get_mut(random.below(writers)).ok_or("a typist")?;
            typist.keystroke(name, &mut random, &mut typing)?;
        }
        step += 1;
        if step % 16 != 0 {
            continue;
        }
        rounds += 1;
        let draining = step > keystrokes;
        for typist in &mut typists {
            typist.send(&mut random, draining);
        }
        let mut order: Vec<usize> = (0..writers).collect();
        for at in (1..order.len()).rev() {
            order.swap(at, random.below(at + 1));
        }
        for at in order {
            let typist = typists.get_mut(at).ok_or("a typist")?;
            let Some((delay, _)) = typist.flight.as_mut() else {
                continue;
            };
            if *delay > 0 {
                *delay -= 1;
                continue;
            }
            let Some((_, records)) = typist.flight.take() else {
                continue;
            };
            let heads = hosted.fold(&records)?;
            typist
                .committed
                .extend(records.iter().map(|(_, counter, _)| *counter));
            for each in &mut typists {
                each.backlog.push(heads.clone());
            }
            let take = random.below(3) != 0;
            typists.get_mut(at).ok_or("a typist")?.land(name, take)?;
        }
        for typist in &mut typists {
            if draining || random.below(2) == 0 {
                let take = draining || random.below(3) != 0;
                typist.land(name, take)?;
            }
        }
        let idle = typists
            .iter()
            .all(|typist| typist.flight.is_none() && typist.device.records.is_empty());
        if draining && idle {
            break;
        }
        if rounds > keystrokes {
            return Err("the typists never went idle".to_owned());
        }
    }
    let mut views = Vec::with_capacity(writers);
    for typist in &mut typists {
        views.push(texted(name, &typist.device.read().map_err(held)?));
    }
    let first = views.first().ok_or("a view")?;
    let mut counts: rustc_hash::FxHashMap<char, usize> = rustc_hash::FxHashMap::default();
    for (held_char, _) in first {
        *counts.entry(*held_char).or_default() += 1;
    }
    let chars = |view: &Typed| view.iter().map(|(c, _)| *c).collect::<Vec<_>>();
    Ok(json!({
        "held": "kinds",
        "kind": name,
        "writers": writers,
        "crowd": true,
        "keystrokes": keystrokes,
        "rounds": rounds,
        "bases": bases(&typists, keystrokes),
        "rekeys": hosted.rekeys,
        "duplicated": counts.values().map(|count| count - 1).sum::<usize>(),
        "resurrected": typing.removed.iter().filter(|c| counts.contains_key(c)).count(),
        "lost": typing.made.iter().filter(|c| !typing.removed.contains(c) && !counts.contains_key(c)).count(),
        "apart": views.iter().any(|view| chars(view) != chars(first)),
        "chars": first.len(),
    }))
}

/// Two devices, each a writer of its own, typing one field of kind `name` (a text, a rich text, or
/// a list's or a tree's one-char items) through `keystrokes` whole-value writes, each diffed
/// against the version its typist was last handed, and acked, with its own keystrokes since
/// (build5.md §9.1); every 16 both send, the deployment folds them in commit order (`late`: the
/// records sent a round before, the round's own still in flight), and both land the answer as a
/// clean jump and take its view, or (`lazy`) only every third round. Every char typed is unique,
/// so the final value reads identities: red on a duplicated, resurrected or lost char, or devices
/// that end apart.
#[expect(
    clippy::too_many_lines,
    reason = "one row of the gate, its typists, rounds and oracle"
)]
fn shared(name: &str, keystrokes: usize, late: bool, lazy: bool) -> Out<Value> {
    let start = std::time::Instant::now();
    let mut random = Random::new(29);
    let mut devices = [
        Containers::empty(kind_of(name)).map_err(held)?,
        Containers::empty(kind_of(name)).map_err(held)?,
    ];
    let mut hosted = Hosted::new(&devices[0]);
    for (writer, device) in (1_u64..).zip(devices.iter_mut()) {
        device.tie = super::world::TIE ^ writer;
        device.ack(0, 0);
    }
    let mut typed: [Typed; 2] = [Vec::new(), Vec::new()];
    let mut handed = [0_u64; 2];
    let mut removed = std::collections::BTreeSet::new();
    let mut made = std::collections::BTreeSet::new();
    let mut next = 0_u32;
    let (mut rounds, mut stale) = (0_usize, 0_usize);
    let mut flight = Vec::new();
    for step in 0..keystrokes + 32 {
        if step < keystrokes {
            let at = random.below(2);
            let (Some(text), Some(device), Some(version)) =
                (typed.get_mut(at), devices.get_mut(at), handed.get(at))
            else {
                return Err("a device".to_owned());
            };
            if random.below(5) == 0 && !text.is_empty() {
                removed.insert(text.remove(random.below(text.len())).0);
            } else {
                let typed_char = char::from_u32(0x1_0000 + next).ok_or("a char")?;
                next += 1;
                made.insert(typed_char);
                text.insert(random.below(text.len() + 1), (typed_char, None));
            }
            if *version != device.sequence {
                stale += 1;
            }
            device
                .write(
                    &written(name, text),
                    *version,
                    0,
                    storage::held::Mutation::default(),
                )
                .map_err(held)?;
            if name == "tree" {
                named(text, &texted(name, &device.read().map_err(held)?));
            }
        }
        if step % 16 != 15 {
            continue;
        }
        rounds += 1;
        let mut sent = Vec::new();
        for (writer, device) in (1_u32..).zip(devices.iter_mut()) {
            device.mint(usize::MAX);
            for (counter, edits) in device.send(usize::MAX) {
                sent.push((writer, counter, edits));
            }
        }
        let records = if late {
            std::mem::replace(&mut flight, sent)
        } else {
            sent
        };
        let heads = hosted.fold(&records)?;
        for (writer, ((device, text), version)) in (1_u32..).zip(
            devices
                .iter_mut()
                .zip(typed.iter_mut())
                .zip(handed.iter_mut()),
        ) {
            device.jump(heads.clone(), Some(writer)).map_err(held)?;
            for (who, counter, _) in &records {
                if *who == writer {
                    device.forget(Dot::own(*counter));
                }
            }
            if lazy && rounds % 3 != 0 {
                continue;
            }
            *version = device.sequence;
            device.ack(0, *version);
            *text = texted(name, &device.read().map_err(held)?);
        }
        if name == "tree" {
            for (device, text) in devices.iter_mut().zip(typed.iter_mut()) {
                named(text, &texted(name, &device.read().map_err(held)?));
            }
        }
    }
    let [first, second] = &mut devices;
    let (one, two) = (
        texted(name, &first.read().map_err(held)?),
        texted(name, &second.read().map_err(held)?),
    );
    let mut counts: rustc_hash::FxHashMap<char, usize> = rustc_hash::FxHashMap::default();
    for (held_char, _) in &one {
        *counts.entry(*held_char).or_default() += 1;
    }
    let duplicated: usize = counts.values().map(|count| count - 1).sum();
    let resurrected = removed.iter().filter(|c| counts.contains_key(c)).count();
    let lost = made
        .iter()
        .filter(|c| !removed.contains(c) && !counts.contains_key(c))
        .count();
    Ok(json!({
        "held": "kinds",
        "kind": name,
        "writers": 2,
        "late": late,
        "lazy": lazy,
        "keystrokes": keystrokes,
        "rounds": rounds,
        "staleWrites": stale,
        "rekeys": hosted.rekeys,
        "duplicated": duplicated,
        "resurrected": resurrected,
        "lost": lost,
        "apart": one != two,
        "chars": one.len(),
        "bases": based(devices.iter(), keystrokes),
        "ms": start.elapsed().as_millis(),
    }))
}

/// A count's chunks as an answer carries them: its one keyed container, its directory and every
/// keyed chunk the deployment holds.
pub(super) fn answered(hosted: &Hosted, status: Option<Status>, counter: u64) -> Out<Chunks> {
    let docs = hosted.docs.first().ok_or("a container")?;
    let mut shelves = Bytes::new();
    docs.directory
        .write(&mut shelves)
        .map_err(|e| e.to_string())?;
    Ok(Chunks::Started {
        control: Version {
            counter,
            nonce: counter + 1,
        },
        seed: hosted.seed,
        seeded: None,
        page: Page {
            row: None,
            digest: u128::from(counter),
        },
        writer: writer(0),
        own: Some(OWN),
        members: Vec::new(),
        status,
        admitted: None,
        landing: Delivery::Chunks {
            containers: vec![Shape {
                address: Vec::new(),
                router: docs.router.clone(),
                shelves: Some(shelves.finish()),
                docs: Vec::new(),
                maps: Vec::new(),
            }],
            docs: docs
                .slots
                .values()
                .map(|slots| (slots.number, slots.encode()))
                .collect(),
            maps: Vec::new(),
            raw: None,
        },
    })
}

/// Where a held count's chunks land against its own record's answer and status.
#[derive(Clone, Copy)]
enum Arrival {
    /// In the status's transition, after the answer.
    WithStatus,
    /// A transition before the status, after the answer.
    BeforeStatus,
    /// Before the answer, the record still on the wire.
    BeforeAnswer,
    /// In the answer, at the push's commit, which folded the record in its write.
    InAnswer,
}

impl Arrival {
    /// The push's answer and the transition after it, the record's chunks in the one `self`
    /// names.
    fn placed(self, hosted: &Hosted, name: &str) -> Out<(Answer, Transition)> {
        let ran = Answer::Ran {
            ts: 2,
            verdicts: vec![Verdict::Applied],
            chunks: match self {
                Self::InAnswer => vec![(name.to_owned(), answered(hosted, None, 1)?)],
                Self::WithStatus | Self::BeforeStatus | Self::BeforeAnswer => Vec::new(),
            },
        };
        let landed = Transition {
            ts: 3,
            chunks: match self {
                Self::InAnswer => Vec::new(),
                Self::WithStatus | Self::BeforeStatus | Self::BeforeAnswer => {
                    vec![(name.to_owned(), answered(hosted, None, 1)?)]
                }
            },
            status: match self {
                Self::WithStatus => vec![(writer(0), name.to_owned(), None, Admission::default())],
                Self::BeforeStatus | Self::BeforeAnswer | Self::InAnswer => Vec::new(),
            },
            ..Transition::default()
        };
        Ok((ran, landed))
    }

    const fn name(self) -> &'static str {
        match self {
            Self::WithStatus => "status with chunks",
            Self::BeforeStatus => "status after chunks",
            Self::BeforeAnswer => "answer after chunks",
            Self::InAnswer => "chunks in the answer",
        }
    }
}

/// A device's count, one pending `+1` its push folded, its chunks landing as `landing` places
/// them: the count it shows after the answer at each transition. The chunks hold the record's
/// difference and the device's status on their snapshot (docs/spec/fields/log.yaml, Slice), so
/// the device shows 1 once it has both the answer and the chunks, never 2.
fn counted(landing: Arrival) -> Out<Value> {
    const NAME: &str = "c";
    let field = Containers::empty(Kind::Count).map_err(held)?;
    let mut hosted = Hosted::new(&field);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), Field::Kinds(Box::new(field)));
    let mut device = Held::new(writer(0));
    device.hold(NAME);
    let first = Transition {
        ts: 1,
        chunks: vec![(
            NAME.to_owned(),
            Chunks::Unstarted {
                page: Page {
                    row: None,
                    digest: 0,
                },
                own: None,
            },
        )],
        ..Transition::default()
    };
    device
        .transition(&mut fields, first)
        .map_err(|e| e.to_string())?;
    let containers = fields
        .get_mut(NAME)
        .and_then(Field::containers_mut)
        .ok_or("a count")?;
    let version = containers.sequence;
    let counter = containers
        .write(&value::Value::Float64(1.0), version, 0, Mutation::default())
        .map_err(held)?
        .ok_or("a record")?;
    let call = flown(&mut device, &mut fields, NAME, &[counter])?;
    let records: Vec<(u32, i64, Vec<Edited>)> = call
        .records
        .iter()
        .map(|(_, counter, edits)| (OWN, *counter, edits.clone()))
        .collect();
    hosted.fold(&records)?;
    let read = |fields: &mut Fields| -> Out<value::Value> {
        fields.get_mut(NAME).ok_or("a count")?.read().map_err(held)
    };
    let (ran, landed) = landing.placed(&hosted, NAME)?;
    let mut shown = Vec::new();
    let mut flying = None;
    if let Arrival::BeforeAnswer = landing {
        device
            .transition(&mut fields, landed)
            .map_err(|e| e.to_string())?;
        flying = Some(read(&mut fields)?);
        device.answer(&mut fields, ran).map_err(|e| e.to_string())?;
        shown.push(read(&mut fields)?);
    } else {
        device.answer(&mut fields, ran).map_err(|e| e.to_string())?;
        device
            .transition(&mut fields, landed)
            .map_err(|e| e.to_string())?;
        shown.push(read(&mut fields)?);
    }
    if let Arrival::BeforeStatus = landing {
        let after = Transition {
            ts: 4,
            status: vec![(writer(0), NAME.to_owned(), None, Admission::default())],
            ..Transition::default()
        };
        device
            .transition(&mut fields, after)
            .map_err(|e| e.to_string())?;
        shown.push(read(&mut fields)?);
    }
    let doubled = shown
        .iter()
        .filter(|value| **value != value::Value::Float64(1.0))
        .count();
    Ok(json!({
        "held": "kinds",
        "kind": "count",
        "case": landing.name(),
        "shown": shown.iter().map(|value| format!("{value:?}")).collect::<Vec<_>>(),
        "inFlight": flying.map(|value| format!("{value:?}")),
        "pending": fields.get(NAME).is_some_and(Field::pending),
        "doubled": doubled,
    }))
}

/// docs/spec/fields/log.yaml, Raw: a device's count holding a pending `+1` while a plain write
/// sets its column to `"oops"`, which the deployment adopts whole and holds raw. The device shows
/// the row's value while the record waits, keeps the record pending until the fold flips it
/// `EMBEDDED_REJECTED`, shows the raw value as its refused view and again once its store reopens,
/// and takes a later write of its kind (5) from the answer that re-adopts it, which a reopen then
/// keeps, a next write counting from it.
#[expect(
    clippy::too_many_lines,
    reason = "one field's transitions in the order they land, each beside its check"
)]
fn rawed() -> Out<Value> {
    const NAME: &str = "c";
    let oops = value::Value::String("oops".to_owned());
    let field = Containers::empty(Kind::Count).map_err(held)?;
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), Field::Kinds(Box::new(field)));
    let mut device = Held::new(writer(0));
    device.hold(NAME);
    let unstarted = Chunks::Unstarted {
        page: Page {
            row: None,
            digest: 0,
        },
        own: None,
    };
    device
        .transition(
            &mut fields,
            Transition {
                ts: 1,
                chunks: vec![(NAME.to_owned(), unstarted)],
                ..Transition::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let containers = fields
        .get_mut(NAME)
        .and_then(Field::containers_mut)
        .ok_or("a count")?;
    let version = containers.sequence;
    let counter = containers
        .write(&value::Value::Float64(1.0), version, 0, Mutation::default())
        .map_err(held)?
        .ok_or("a record")?;
    flown(&mut device, &mut fields, NAME, &[counter])?;
    device
        .answer(
            &mut fields,
            Answer::Ran {
                ts: 2,
                verdicts: vec![Verdict::Applied],
                chunks: Vec::new(),
            },
        )
        .map_err(|e| e.to_string())?;
    let stale = Hosted::new(
        fields
            .get_mut(NAME)
            .and_then(Field::containers_mut)
            .ok_or("a count")?,
    );
    let raw = |status: Option<Status>, counter: u64| -> Out<Chunks> {
        let Chunks::Started {
            control,
            seed,
            page,
            writer,
            own,
            members,
            status,
            landing: Delivery::Chunks { containers, .. },
            ..
        } = answered(&stale, status, counter)?
        else {
            return Err("a started answer".to_owned());
        };
        Ok(Chunks::Started {
            control,
            seed,
            seeded: None,
            page,
            writer,
            own,
            members,
            status,
            admitted: None,
            landing: Delivery::Chunks {
                containers,
                docs: Vec::new(),
                maps: Vec::new(),
                raw: Some(Box::new(oops.clone())),
            },
        })
    };
    let read = |fields: &mut Fields| -> Out<value::Value> {
        fields.get_mut(NAME).ok_or("a count")?.read().map_err(held)
    };
    let waiting = Status {
        counter,
        through: None,
    };
    device
        .transition(
            &mut fields,
            Transition {
                ts: 3,
                chunks: vec![(NAME.to_owned(), raw(Some(waiting), 2)?)],
                ..Transition::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let held_raw = read(&mut fields)? == oops;
    let still = fields.get(NAME).is_some_and(Field::pending);
    let settled = device
        .transition(
            &mut fields,
            Transition {
                ts: 4,
                markers: vec![Marker {
                    id: 1,
                    writer: writer(0),
                    field: NAME.to_owned(),
                    flipped: vec![(waiting.counter, Code::Rejected)],
                }],
                chunks: vec![(NAME.to_owned(), raw(None, 3)?)],
                ..Transition::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let refused: Vec<(Code, bool)> = settled
        .iter()
        .filter_map(|settled| match settled {
            Settled::Refused { code, shown, .. } => Some((*code, *shown == oops)),
            Settled::Folded { .. } | Settled::Replaced { .. } => None,
        })
        .collect();
    let after = read(&mut fields)? == oops;
    let kept = fields.get(NAME).is_some_and(Field::pending);
    let dir = std::env::temp_dir().join("bench-held-kinds-raw");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let at = FieldAt::new("notes", "notes|row", NAME);
    let reopen = |fields: &mut Fields| -> Out<()> {
        let field = fields.get_mut(NAME).ok_or("a count")?;
        let flush = field.flush().map_err(held)?;
        let store = super::held::opened(&db)?;
        store.held().write(at, &flush).map_err(held)?;
        store.close().map_err(held)?;
        drop(store);
        let store = super::held::opened(&db)?;
        let stored = store
            .held()
            .read(at)
            .map_err(held)?
            .ok_or("no held field stored")?;
        store.close().map_err(held)?;
        fields.insert(
            NAME.to_owned(),
            Field::open(&Kind::Count, &stored).map_err(held)?,
        );
        Ok(())
    };
    reopen(&mut fields)?;
    let reopened = read(&mut fields)? == oops;
    let five = Containers::seed(Kind::Count, &value::Value::Float64(5.0), NAME).map_err(held)?;
    let adopted = Hosted::new(&five);
    device
        .transition(
            &mut fields,
            Transition {
                ts: 5,
                chunks: vec![(NAME.to_owned(), answered(&adopted, None, 4)?)],
                ..Transition::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let back = read(&mut fields)?;
    reopen(&mut fields)?;
    let cleared = read(&mut fields)?;
    std::fs::remove_dir_all(&dir).ok();
    let containers = fields
        .get_mut(NAME)
        .and_then(Field::containers_mut)
        .ok_or("a count")?;
    let version = containers.sequence;
    containers
        .write(&value::Value::Float64(6.0), version, 0, Mutation::default())
        .map_err(held)?
        .ok_or("a record")?;
    let next = read(&mut fields)?;
    Ok(json!({
        "held": "kinds",
        "kind": "count",
        "case": "raw",
        "rawWhilePending": held_raw,
        "pendingWhileRaw": still,
        "refused": refused.iter().map(|(code, shown)| json!({ "code": format!("{code:?}"), "shownRaw": shown })).collect::<Vec<_>>(),
        "rawAfterRefusal": after,
        "pendingAfterRefusal": kept,
        "rawAfterReopen": reopened,
        "reseeded": format!("{back:?}"),
        "reseededAfterReopen": format!("{cleared:?}"),
        "next": format!("{next:?}"),
        "pass": held_raw
            && still
            && refused.as_slice() == [(Code::Rejected, true)]
            && after
            && !kept
            && reopened
            && back == value::Value::Float64(5.0)
            && cleared == back
            && next == value::Value::Float64(6.0),
    }))
}

/// The `raw` check's large values a list or set column holds past half a document
/// (`packages/embedded/bench/linear/large.ts`), each with the item or member the device's next
/// edit appends.
fn larges() -> Vec<(&'static str, Kind, value::Value, value::Value)> {
    let lows = |at: i64| {
        value::Value::Array(
            (0..8192)
                .map(|n| value::Value::Int64(i64::MIN + at * 8192 + n))
                .collect(),
        )
    };
    let item = value::Value::Array((0..14).map(lows).collect());
    let one = |n: i64| value::Value::Array(vec![value::Value::Array(vec![value::Value::Int64(n)])]);
    let text = |char: char, n: usize| value::Value::String(char.to_string().repeat(n));
    let list = Kind::List(Box::new(Kind::Value));
    vec![
        (
            "head",
            list.clone(),
            value::Value::Array(vec![item.clone()]),
            one(1),
        ),
        (
            "tail",
            list,
            value::Value::Array(vec![one(0), item]),
            one(1),
        ),
        (
            "pair",
            Kind::Set,
            value::Value::Array(vec![text('a', 1), text('b', 524_000), text('c', 524_000)]),
            text('z', 1),
        ),
        (
            "thirds",
            Kind::Set,
            value::Value::Array(vec![
                text('a', 300_000),
                text('b', 300_000),
                text('c', 300_000),
            ]),
            text('z', 1),
        ),
    ]
}

/// docs/spec/fields/log.yaml, Parted: a device seeds a list or set column past half a document
/// from the row as the deployment adopts it, holds it in its kind (never raw), and its next edit
/// appends one item or member as one small record the deployment's fold takes, the device then
/// showing the edit; counted along the way.
fn large(name: &str, kind: &Kind, value: &value::Value, added: &value::Value) -> Out<Value> {
    const NAME: &str = "large";
    let mut field = Field::seed(kind, Some(value), NAME).map_err(held)?;
    let seeded_raw = field.raw().is_some();
    let seeded = field.read().map_err(held)? == *value;
    let flush = field.flush().map_err(held)?;
    let sizes: Vec<usize> = flush
        .docs
        .iter()
        .filter_map(|(_, _, _, bytes)| bytes.as_ref().map(Vec::len))
        .collect();
    let mut hosted = Hosted::new(field.containers_mut().ok_or("a container field")?);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    let mut device = Held::new(writer(0));
    device.hold(NAME);
    let unstarted = Chunks::Unstarted {
        page: Page {
            row: None,
            digest: 0,
        },
        own: None,
    };
    device
        .transition(
            &mut fields,
            Transition {
                ts: 1,
                chunks: vec![(NAME.to_owned(), unstarted)],
                ..Transition::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let value::Value::Array(mut items) = value.clone() else {
        return Err("an array".to_owned());
    };
    items.push(added.clone());
    let edited = value::Value::Array(items);
    let containers = fields
        .get_mut(NAME)
        .and_then(Field::containers_mut)
        .ok_or("a container field")?;
    let version = containers.sequence;
    let counter = containers
        .write(&edited, version, 0, Mutation::default())
        .map_err(held)?
        .ok_or("a record")?;
    let call = flown(&mut device, &mut fields, NAME, &[counter])?;
    let records: Vec<(u32, i64, Vec<Edited>)> = call
        .records
        .iter()
        .map(|(_, counter, edits)| (OWN, *counter, edits.clone()))
        .collect();
    let ops: usize = records
        .iter()
        .flat_map(|(_, _, edits)| edits)
        .map(|edited| edited.ops.len())
        .sum();
    let folded = hosted.fold(&records).map(|_| true);
    device
        .answer(
            &mut fields,
            Answer::Ran {
                ts: 2,
                verdicts: vec![Verdict::Applied],
                chunks: Vec::new(),
            },
        )
        .map_err(|e| e.to_string())?;
    let field = fields.get_mut(NAME).ok_or("the field")?;
    let shown = field.read().map_err(held)? == edited;
    Ok(json!({
        "held": "kinds",
        "case": format!("large {name}"),
        "seededRaw": seeded_raw,
        "seeded": seeded,
        "docs": sizes.len(),
        "bytes": sizes.iter().sum::<usize>(),
        "largest": sizes.iter().max(),
        "records": records.len(),
        "ops": ops,
        "folded": format!("{folded:?}"),
        "shown": shown,
        "pass": !seeded_raw && seeded && records.len() == 1 && folded.is_ok() && shown,
    }))
}

/// The [`rawed`] row, and a [`large`] row each of [`larges`].
pub(super) fn raw(red: &mut Vec<String>) {
    let line = rawed().unwrap_or_else(
        |refused| json!({ "held": "kinds", "kind": "count", "case": "raw", "refused": refused }),
    );
    println!("{line}");
    if line.get("pass") != Some(&Value::Bool(true)) {
        red.push("kinds count raw: the device read apart from the row's raw value".to_owned());
    }
    for (name, kind, value, added) in larges() {
        let line = large(name, &kind, &value, &added).unwrap_or_else(
            |refused| json!({ "held": "kinds", "case": format!("large {name}"), "refused": refused }),
        );
        println!("{line}");
        if line.get("pass") != Some(&Value::Bool(true)) {
            red.push(format!(
                "large {name}: the device did not hold its seed and fold its next edit"
            ));
        }
    }
}

/// The [`crowd`] rows: ten typists of each kind at the sizes [`typed`] names.
fn crowded(red: &mut Vec<String>) {
    for name in ["text", "rich", "list", "tree"] {
        for keystrokes in typed(name) {
            let line = crowd(name, 10, keystrokes).unwrap_or_else(
                |refused| json!({ "held": "kinds", "kind": name, "writers": 10, "crowd": true, "keystrokes": keystrokes, "refused": refused }),
            );
            println!("{line}");
            let clean = ["duplicated", "resurrected", "lost"]
                .iter()
                .all(|key| line.get(*key) == Some(&json!(0)))
                && line.get("apart") == Some(&Value::Bool(false));
            if !clean {
                red.push(format!(
                    "kinds {name} ten typists: a char lost, duplicated or resurrected, devices apart, or a refusal"
                ));
            }
        }
    }
}

/// The chars a text holds in the deployment's first chunk, and those a record adds to push it past
/// the bound.
const BORN: usize = 3000;
const GROWN: usize = 2000;

/// A spread text's chars past the hot one, cut into chunks of their own by the deployment's first
/// fold, and the pending edits of a spread row that land in the chunk the re-key cuts.
const TAIL: usize = 30_000;
const HOT: usize = 50;

/// Where a rekey row's pending edits land: every one in the chunk the re-key cuts, or [`HOT`] of
/// them there and the rest in the chunks past it, which the re-key leaves.
#[derive(Clone, Copy)]
enum Spread {
    Hot,
    Apart,
}

impl Spread {
    const fn name(self) -> &'static str {
        match self {
            Self::Hot => "hot",
            Self::Apart => "apart",
        }
    }
}

/// A text (or list) of `BORN` chars the deployment holds (and, `Apart`, [`TAIL`] more in chunks after it),
/// one record then adding `GROWN` more amid its first chunk, which the deployment's fold cuts and
/// re-keys, installed as a clean jump with `pending` small edits still pending after it, placed as
/// `spread` says: the refold the jump's re-key costs the next call, counted in bytes the allocator
/// gave, and the pending records that read the re-keyed chunk.
fn rekeyed(name: &str, pending: usize, spread: Spread) -> Out<Value> {
    let mut random = Random::new(31);
    let mut field = Containers::empty(kind_of(name)).map_err(held)?;
    let mut hosted = Hosted::new(&field);
    let mut items: Vec<i64> = Vec::new();
    let tail = match spread {
        Spread::Hot => 0,
        Spread::Apart => TAIL,
    };
    let mut last = valued(name, &items);
    let mut rekeys = 0;
    for (grow, edits) in [(BORN + tail, 0), (GROWN, pending)] {
        let born: Vec<i64> = (0..grow)
            .map(|_| i64::try_from(random.below(1000)).unwrap_or(0))
            .collect();
        let at = (BORN / 2).min(items.len());
        items.splice(at..at, born);
        last = valued(name, &items);
        field
            .write(&last, field.sequence, 0, Mutation::default())
            .map_err(held)?;
        for index in 0..edits {
            let hot = BORN + GROWN;
            let (from, to) = match spread {
                Spread::Apart if index >= HOT => (hot + tail / 2, items.len()),
                _ => (0, hot.min(items.len())),
            };
            let place = from + random.below(to - from + 1);
            items.insert(place, i64::try_from(random.below(1000)).unwrap_or(0));
            let written = valued(name, &items);
            field
                .write(&written, field.sequence, 0, Mutation::default())
                .map_err(held)?;
            last = written;
        }
        field.mint(1);
        let sent = field.send(1);
        let records: Vec<(u32, i64, Vec<Edited>)> = sent
            .iter()
            .map(|(counter, edits)| (OWN, *counter, edits.clone()))
            .collect();
        rekeys = hosted.rekeys;
        let heads = hosted.fold(&records)?;
        field.jump(heads, Some(OWN)).map_err(held)?;
        for (counter, _) in &sent {
            field.forget(Dot::own(*counter));
        }
        if edits == 0 {
            field.freshen().map_err(held)?;
        }
    }
    let rekeys = hosted.rekeys - rekeys;
    let records = field.folds.records;
    let (refold, freshened) = crate::HEAP.measure(|| field.freshen());
    freshened.map_err(held)?;
    let refolded = field.folds.records - records;
    let again = field.read().map_err(held)?;
    let readers = match spread {
        Spread::Hot => pending,
        Spread::Apart => HOT.min(pending),
    };
    let bytes = usize::try_from(refold.allocated).unwrap_or(usize::MAX);
    Ok(json!({
        "held": "rekey",
        "kind": name,
        "spread": spread.name(),
        "pending": field.records.len(),
        "readers": readers,
        "rekeys": rekeys,
        "same": unnamed(&crate::nested::nested(&again)) == unnamed(&crate::nested::nested(&last)),
        "refolded/rekey": ratio(usize::try_from(refolded).unwrap_or(usize::MAX), rekeys),
        "refoldBytes/rekey": ratio(bytes, rekeys),
        "refoldBytes/reader": ratio(bytes, readers),
    }))
}

/// A re-key's refold of one text or list under 100 pending edits and under 1000. Red where the jump
/// re-keyed nothing, the value changed, or the records a re-key folds again grow past 3x with the
/// edits pending; where, every edit in the re-keyed chunk, the bytes it allocates for each grow past
/// 3x; and where, [`HOT`] of them in it and the rest in chunks it leaves, the bytes of the re-key
/// grow past 1.5x, for a re-key costs what it moved (Principle 7).
fn rekeys(red: &mut Vec<String>, name: &str) {
    for spread in [Spread::Hot, Spread::Apart] {
        let rows =
            rekeyed(name, 100, spread).and_then(|small| Ok((small, rekeyed(name, 1000, spread)?)));
        let (small, large) = match rows {
            Ok(rows) => rows,
            Err(refused) => {
                println!(
                    "{}",
                    json!({ "held": "rekey", "kind": name, "spread": spread.name(), "refused": refused })
                );
                red.push(format!("rekey {name} {}: {refused}", spread.name()));
                return;
            }
        };
        println!("{small}\n{large}");
        let what = format!("rekey {name} {}", spread.name());
        match spread {
            Spread::Hot => super::held::grown(
                red,
                &what,
                &small,
                &large,
                &["refolded/rekey", "refoldBytes/reader"],
            ),
            Spread::Apart => {
                super::held::grown(red, &what, &small, &large, &["refolded/rekey"]);
                let key = "refoldBytes/rekey";
                let (few, many) = (super::ratio(&small, key), super::ratio(&large, key));
                if many.is_nan() || few.is_nan() || many > few.max(1.0) * 1.5 {
                    red.push(format!("{what} {key}: {many} at 10x against {few}"));
                }
            }
        }
        for line in [&small, &large] {
            if line.get("same") != Some(&Value::Bool(true)) {
                red.push(format!("{what}: the jump moved the value the device wrote"));
            }
            if line.get("rekeys").and_then(Value::as_u64) == Some(0) {
                red.push(format!("{what}: the jump re-keyed nothing"));
            }
        }
    }
}

/// The members a set holds in the deployment's first slots document, those a record adds amid
/// them to push it past the bound, and a spread set's members past them, cut into documents of
/// their own by the deployment's first fold; a spread row's adds past [`HOT`] name members from
/// [`LATE`] on, past every member the first document holds.
const MEMBERS: usize = 200;
const JOINED: usize = 400;
const PAST: usize = 3000;
const LATE: usize = 500_000;

/// A set of `members`, each member named under `prefix` by its number.
fn membered(members: &BTreeSet<(char, u32)>) -> value::Value {
    value::Value::Array(
        members
            .iter()
            .map(|(prefix, number)| value::Value::String(format!("{prefix}{number:06}")))
            .collect(),
    )
}

/// The keyed counterpart of [`rekeyed`]: a set of [`MEMBERS`] the deployment holds in its first
/// slots document (and, `Apart`, [`PAST`] more after them in documents of their own), one record
/// then adding [`JOINED`] more amid the first, which the deployment's fold splits, installed as a
/// clean jump with `pending` one-member adds still pending after it, placed as `spread` says: the
/// refold the split costs the next call, counted in bytes the allocator gave, and the pending
/// records that read the split document.
fn split(pending: usize, spread: Spread) -> Out<Value> {
    let mut random = Random::new(37);
    let mut field = Containers::empty(Kind::Set).map_err(held)?;
    let mut hosted = Hosted::new(&field);
    let mut members: BTreeSet<(char, u32)> = BTreeSet::new();
    let mut add = |members: &mut BTreeSet<(char, u32)>, prefix: char, from: usize| loop {
        let number = u32::try_from(from + random.below(1_000_000 - from)).unwrap_or(0);
        if members.insert((prefix, number)) {
            break;
        }
    };
    let past = match spread {
        Spread::Hot => 0,
        Spread::Apart => PAST,
    };
    let mut last = membered(&members);
    let mut shelves = 0;
    for (round, (joined, edits)) in [(MEMBERS, 0), (JOINED, pending)].into_iter().enumerate() {
        for _ in 0..joined {
            add(&mut members, 'a', 0);
        }
        if round == 0 {
            for _ in 0..past {
                add(&mut members, 'z', 0);
            }
        }
        last = membered(&members);
        field
            .write(&last, field.sequence, 0, Mutation::default())
            .map_err(held)?;
        for index in 0..edits {
            let (prefix, from) = match spread {
                Spread::Apart if index >= HOT => ('z', LATE),
                _ => ('a', 0),
            };
            add(&mut members, prefix, from);
            last = membered(&members);
            field
                .write(&last, field.sequence, 0, Mutation::default())
                .map_err(held)?;
        }
        field.mint(1);
        let sent = field.send(1);
        let records: Vec<(u32, i64, Vec<Edited>)> = sent
            .iter()
            .map(|(counter, edits)| (OWN, *counter, edits.clone()))
            .collect();
        shelves = field
            .containers
            .values()
            .next()
            .map_or(0, |held| held.head.directory.shelves().len());
        let heads = hosted.fold(&records)?;
        field.jump(heads, Some(OWN)).map_err(held)?;
        for (counter, _) in &sent {
            field.forget(Dot::own(*counter));
        }
        if edits == 0 {
            field.freshen().map_err(held)?;
        }
    }
    let splits = field
        .containers
        .values()
        .next()
        .map_or(0, |held| held.head.directory.shelves().len())
        .saturating_sub(shelves);
    let records = field.folds.records;
    let (refold, freshened) = crate::HEAP.measure(|| field.freshen());
    freshened.map_err(held)?;
    let refolded = field.folds.records - records;
    let again = field.read().map_err(held)?;
    let readers = match spread {
        Spread::Hot => pending,
        Spread::Apart => HOT.min(pending),
    };
    let bytes = usize::try_from(refold.allocated).unwrap_or(usize::MAX);
    Ok(json!({
        "held": "split",
        "kind": "set",
        "spread": spread.name(),
        "pending": field.records.len(),
        "readers": readers,
        "shelves": shelves,
        "splits": splits,
        "same": again == last,
        "refolded/split": ratio(usize::try_from(refolded).unwrap_or(usize::MAX), splits),
        "refoldBytes/split": ratio(bytes, splits),
        "refoldBytes/reader": ratio(bytes, readers),
    }))
}

/// [`split`] under 100 pending adds and under 1000, bounded as [`rekeys`] bounds a re-key: red
/// where the deployment split nothing, the value changed, or the records a split folds again grow
/// past 3x with the adds pending; where, every add in the split document, the bytes it allocates
/// for each grow past 3x; and where, [`HOT`] of them in it and the rest in documents it leaves,
/// the bytes of the split grow past 1.5x, for a split costs what it moved (Principle 7).
fn splits(red: &mut Vec<String>) {
    for spread in [Spread::Hot, Spread::Apart] {
        let rows = split(100, spread).and_then(|small| Ok((small, split(1000, spread)?)));
        let (small, large) = match rows {
            Ok(rows) => rows,
            Err(refused) => {
                println!(
                    "{}",
                    json!({ "held": "split", "kind": "set", "spread": spread.name(), "refused": refused })
                );
                red.push(format!("split set {}: {refused}", spread.name()));
                return;
            }
        };
        println!("{small}\n{large}");
        let what = format!("split set {}", spread.name());
        match spread {
            Spread::Hot => super::held::grown(
                red,
                &what,
                &small,
                &large,
                &["refolded/split", "refoldBytes/reader"],
            ),
            Spread::Apart => {
                super::held::grown(red, &what, &small, &large, &["refolded/split"]);
                let key = "refoldBytes/split";
                let (few, many) = (super::ratio(&small, key), super::ratio(&large, key));
                if many.is_nan() || few.is_nan() || many > few.max(1.0) * 1.5 {
                    red.push(format!("{what} {key}: {many} at 10x against {few}"));
                }
            }
        }
        for line in [&small, &large] {
            if line.get("same") != Some(&Value::Bool(true)) {
                red.push(format!("{what}: the jump moved the value the device wrote"));
            }
            if line.get("splits").and_then(Value::as_u64) == Some(0) {
                red.push(format!("{what}: the jump split nothing"));
            }
        }
    }
}

/// docs/spec/fields/log.yaml, Isolated: a field of kind `name` written 64 times offline and sent
/// as one call, its middle record breaking an invariant in the deployment's fold; the device lands
/// the chunks, forgets what folded and keeps the refused record's write as its `rejected`
/// revision; then 64 writes more over what it reads then, sent and folded whole. Red unless only that record and its later
/// namers are refused, every other record folds, its revision is the value the device wrote with
/// it, and the next call folds whole and leaves the value the device wrote.
fn isolated(name: &str) -> Out<Value> {
    const CALL: usize = 64;
    let mut random = Random::new(29);
    let mut field = Containers::empty(kind_of(name)).map_err(held)?;
    let mut hosted = Hosted::new(&field);
    let mut items: Vec<i64> = Vec::new();
    let mut last = field.read().map_err(held)?;
    let mut call = |field: &mut Containers,
                    last: &mut value::Value,
                    from: usize|
     -> Out<std::collections::BTreeMap<i64, value::Value>> {
        let mut wrote = std::collections::BTreeMap::new();
        for index in from..from + CALL {
            let written = next(name, &mut random, &mut items, last, index);
            field.freshen().map_err(held)?;
            let counter = field
                .write(&written, field.sequence, 0, Mutation::default())
                .map_err(held)?;
            *last = field.read().map_err(held)?;
            if let Some(counter) = counter {
                wrote.insert(counter, last.clone());
            }
        }
        field.mint(CALL);
        Ok(wrote)
    };
    let wrote = call(&mut field, &mut last, 0)?;
    let sent: Vec<(u32, i64, Vec<Edited>)> = field
        .send(CALL)
        .into_iter()
        .map(|(counter, edits)| (OWN, counter, edits))
        .collect();
    let forced = sent
        .get(CALL / 2)
        .map(|(_, counter, _)| *counter)
        .ok_or("isolated: a call shorter than its middle")?;
    let (heads, refused) = hosted.refusing(&sent, forced)?;
    let mut kept = 0usize;
    for counter in &refused {
        let image = field.image(*counter).map_err(held)?;
        let written = wrote
            .get(counter)
            .ok_or("isolated: a refused record unwritten")?;
        if unnamed(&crate::nested::nested(&image)) == unnamed(&crate::nested::nested(written)) {
            kept += 1;
        }
    }
    field.jump(heads, Some(OWN)).map_err(held)?;
    for (_, counter, _) in &sent {
        field.forget(Dot::own(*counter));
    }
    field.freshen().map_err(held)?;
    let landed = field.records.len();
    last = field.read().map_err(held)?;
    call(&mut field, &mut last, CALL)?;
    let again: Vec<(u32, i64, Vec<Edited>)> = field
        .send(CALL)
        .into_iter()
        .map(|(counter, edits)| (OWN, counter, edits))
        .collect();
    let heads = hosted.fold(&again)?;
    field.jump(heads, Some(OWN)).map_err(held)?;
    for (_, counter, _) in &again {
        field.forget(Dot::own(*counter));
    }
    field.freshen().map_err(held)?;
    let now = field.read().map_err(held)?;
    Ok(json!({
        "held": "isolated",
        "kind": name,
        "sent": sent.len(),
        "forced": refused.contains(&forced),
        "refused": refused.len(),
        "folded": sent.len() - refused.len(),
        "kept": kept,
        "landedPending": landed,
        "after": again.len(),
        "same": unnamed(&crate::nested::nested(&now)) == unnamed(&crate::nested::nested(&last)),
    }))
}

/// [`isolated`] for every kind: red unless the forced record is refused, each refusal keeps its
/// write, and the next call folds whole to the value the device wrote.
fn isolate(red: &mut Vec<String>, names: &[&str]) {
    for name in names {
        let name = *name;
        let line = isolated(name).unwrap_or_else(
            |refused| json!({ "held": "isolated", "kind": name, "refused": refused }),
        );
        println!("{line}");
        let clean = line.get("forced") == Some(&Value::Bool(true))
            && line.get("kept") == line.get("refused")
            && line.get("landedPending") == Some(&json!(0))
            && line.get("same") == Some(&Value::Bool(true));
        if !clean {
            red.push(format!(
                "kinds {name} isolated: a broken record not refused alone, its write lost, or the field stopped"
            ));
        }
    }
}

/// The deployment's list field as a chunk answer at `page` carries it to a writer the field's
/// dictionary has not named: its one container's router and id index, and every chunk and ids
/// document, as `embedded:pull` spells them.
fn listed(hosted: &Hosted, page: Page) -> Out<Chunks> {
    let docs = hosted.docs.first().ok_or("a container")?;
    let mut shelves = Bytes::new();
    docs.index.write(&mut shelves).map_err(|e| e.to_string())?;
    let mut encoded = Vec::with_capacity(docs.chunks.len() + docs.ids.len());
    for chunk in docs.chunks.values() {
        encoded.push((chunk.inc, chunk.encode().map_err(|e| e.to_string())?));
    }
    for ids in docs.ids.values() {
        encoded.push((ids.number, ids.encode().map_err(|e| e.to_string())?));
    }
    Ok(Chunks::Started {
        control: Version {
            counter: u64::from(hosted.version),
            nonce: u64::from(hosted.version) + 1,
        },
        seed: hosted.seed,
        seeded: None,
        page,
        writer: writer(3),
        own: None,
        members: Vec::new(),
        status: None,
        admitted: None,
        landing: Delivery::Chunks {
            containers: vec![Shape {
                address: Vec::new(),
                router: docs.router.clone(),
                shelves: Some(shelves.finish()),
                docs: Vec::new(),
                maps: Vec::new(),
            }],
            docs: encoded,
            maps: Vec::new(),
            raw: None,
        },
    })
}

/// The list items of `value`, each an integer.
fn items(value: &value::Value) -> Vec<i64> {
    let value::Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            value::Value::Int64(item) => Some(*item),
            _ => None,
        })
        .collect()
}

/// docs/spec/fields/log.yaml, Unlanded: a list born `[]` that writers 1 and 2 started, `[1]`
/// then `[1, 2]`, and a third device that holds no chunk answer (`stale`: one from before the
/// field started, its page moved since) and seeds its field from the row as it renders, then
/// writes `wrote` once, a 3 placed among them, and `late` another writer wrote after it seeded. The deployment admits a place only under the tie its dictionary gives
/// the place's index, its first state's adoption of `[]` at index 0 ([`untied`]), so a record
/// keyed against the device's seed, whose adoption of `[1, 2]` index 0 spells, is refused. As the
/// push lane does, the record waits until its field is keyed ([`Held::keys`]), its chunks asked
/// for meanwhile, and the started answer's landing ends the wait, keying it again on the log.
#[expect(
    clippy::too_many_lines,
    reason = "one row of the gate, its three writers and the answer that ends the wait"
)]
fn unlanded(stale: bool, late: Option<&[i64]>, wrote: &[i64]) -> Out<Value> {
    const NAME: &str = "order";
    let kind = kind_of("list");
    let born = Containers::empty(kind.clone()).map_err(held)?;
    let mut hosted = Hosted::new(&born);
    let mut hasher = value::Hasher::new(value::Domain::PLAIN);
    hasher.value(&value::Value::Array(Vec::new()));
    let digest = value::Hex::encode(&hasher.finish());
    let adopted = sequence::Writer::adopt(NAME, (0, ""), digest.get(..32).unwrap_or(&digest));
    hosted.name(0, adopted.tie());
    let mut heads = Vec::new();
    for (index, wrote) in [(1_u32, vec![1_i64]), (2, vec![1, 2])] {
        let tie = super::world::TIE ^ u64::from(index);
        hosted.name(index, tie);
        let mut device = Containers::empty(kind.clone()).map_err(held)?;
        device.tie = tie;
        device.ack(0, 0);
        if !heads.is_empty() {
            device
                .jump(merged(vec![heads.clone()]), Some(index))
                .map_err(held)?;
        }
        device
            .write(
                &valued("list", &wrote),
                device.sequence,
                0,
                Mutation::default(),
            )
            .map_err(held)?;
        device.mint(usize::MAX);
        let records: Vec<(u32, i64, Vec<Edited>)> = device
            .send(usize::MAX)
            .into_iter()
            .map(|(counter, edits)| (index, counter, edits))
            .collect();
        let folded = hosted.fold(&records)?;
        heads = merged(vec![heads, folded]);
    }
    let mut row = Containers::empty(kind.clone()).map_err(held)?;
    row.jump(heads.clone(), None).map_err(held)?;
    let rendered = row.read().map_err(held)?;
    let own = writer(3);
    hosted.name(3, own.tie());
    if let Some(late) = late {
        let tie = super::world::TIE ^ 4;
        hosted.name(4, tie);
        let mut device = Containers::empty(kind.clone()).map_err(held)?;
        device.tie = tie;
        device.ack(0, 0);
        device.jump(heads, Some(4)).map_err(held)?;
        device
            .write(
                &valued("list", late),
                device.sequence,
                0,
                Mutation::default(),
            )
            .map_err(held)?;
        device.mint(usize::MAX);
        let records: Vec<(u32, i64, Vec<Edited>)> = device
            .send(usize::MAX)
            .into_iter()
            .map(|(counter, edits)| (4, counter, edits))
            .collect();
        hosted.fold(&records)?;
    }
    let moved = Page {
        row: Some(Version {
            counter: u64::from(hosted.version),
            nonce: 7,
        }),
        digest: 2,
    };
    let mut fields = Fields::new();
    let mut device = Held::new(own);
    if stale {
        let unstarted = Page {
            row: None,
            digest: 0,
        };
        fields.insert(
            NAME.to_owned(),
            Field::seed(&kind, Some(&value::Value::Array(Vec::new())), NAME).map_err(held)?,
        );
        device.hold(NAME);
        let first = Transition {
            ts: 1,
            pages: vec![(NAME.to_owned(), unstarted)],
            chunks: vec![(
                NAME.to_owned(),
                Chunks::Unstarted {
                    page: unstarted,
                    own: None,
                },
            )],
            ..Transition::default()
        };
        device
            .transition(&mut fields, first)
            .map_err(|e| e.to_string())?;
        let paged = Transition {
            ts: 2,
            pages: vec![(NAME.to_owned(), moved)],
            ..Transition::default()
        };
        device
            .transition(&mut fields, paged)
            .map_err(|e| e.to_string())?;
    }
    let mut seeded = Field::seed(&kind, Some(&rendered), NAME).map_err(held)?;
    seeded.write_as(own).map_err(held)?;
    let version = seeded.sequence();
    let counter = seeded
        .write(
            &valued("list", wrote),
            version,
            (0, Mutation::default()),
            &mut || Ok(true),
        )
        .map_err(held)?
        .ok_or("a record")?;
    fields.insert(NAME.to_owned(), seeded);
    let waited = !device
        .keys(&mut fields, NAME, None, false)
        .map_err(|e| e.to_string())?;
    let asked = device.wants(NAME).chunks.is_some();
    let answer = Transition {
        ts: 3,
        chunks: vec![(NAME.to_owned(), listed(&hosted, moved)?)],
        ..Transition::default()
    };
    let landed = device
        .transition(&mut fields, answer)
        .map_err(|e| e.to_string())?;
    let unpaired = landed.iter().find_map(|each| match each {
        Settled::Refused {
            counter: refused,
            code,
            ..
        } if *refused == counter => Some(*code),
        Settled::Refused { .. } | Settled::Folded { .. } | Settled::Replaced { .. } => None,
    });
    if let Some(code) = unpaired {
        let shown = fields.get_mut(NAME).ok_or("a list")?.read().map_err(held)?;
        return Ok(json!({
            "held": "unlanded",
            "kind": "list",
            "late": late,
            "row": items(&rendered),
            "wrote": wrote,
            "waited": waited,
            "asked": asked,
            "unpaired": format!("{code:?}"),
            "shown": items(&shown),
        }));
    }
    if !device
        .keys(&mut fields, NAME, None, false)
        .map_err(|e| e.to_string())?
    {
        return Err("the record still waits once the chunk answer landed".to_owned());
    }
    let mut cursor = None;
    let (_, _, fence) = device
        .minted(&mut fields, NAME, counter, &mut cursor)
        .map_err(|e| e.to_string())?;
    let call = device
        .fly(&mut fields, &[(NAME.to_owned(), counter)], fence)
        .map_err(|e| e.to_string())?;
    let shown = fields.get_mut(NAME).ok_or("a list")?.read().map_err(held)?;
    let records: Vec<(u32, i64, Vec<Edited>)> = call
        .records
        .iter()
        .map(|(_, counter, edits)| (3, *counter, edits.clone()))
        .collect();
    let (refused, after) = match hosted.fold(&records) {
        Ok(folded) => {
            let mut probe = Containers::empty(kind).map_err(held)?;
            probe.jump(merged(vec![folded]), None).map_err(held)?;
            (None, items(&probe.read().map_err(held)?))
        }
        Err(refused) => (Some(refused), Vec::new()),
    };
    Ok(json!({
        "held": "unlanded",
        "kind": "list",
        "answer": if stale { "unstarted, page moved" } else { "none" },
        "late": late,
        "row": items(&rendered),
        "wrote": wrote,
        "shown": items(&shown),
        "waited": waited,
        "asked": asked,
        "refused": refused,
        "after": after,
        "duplicated": after.len().saturating_sub(after.iter().collect::<BTreeSet<_>>().len()),
    }))
}

/// One [`unlanded`] case: a stale answer, the other writer's late value, the device's write.
type Unlanded<'a> = (bool, Option<&'a [i64]>, &'a [i64]);

/// [`unlanded`] with no answer, with one from before the field started, and with another writer
/// that wrote `late` after the device seeded: a 4 appended, the 1 removed, or both. The device
/// inserts a 3 last, between and first, and also removes an item beside it: the 1 the other writer
/// removed too, or the 2. Red unless the record waited on its answer and was admitted, and the
/// field ends, on the deployment and the device alike, holding each item once: the row's items
/// neither writer removed and the items either added, no removed one back, the device's in the
/// order it wrote. An item the other writer removed is one of the device's seed, of another value
/// than the field was born from, that the log holds no item alike of. Where every item of the log
/// pairs with one of the seed, a drop of it does nothing, as a drop of an item the log no longer
/// holds, and an insert placed right after it lands after the item before it
/// (docs/spec/fields/log.yaml, Unlanded). Beside a stray, the 4 the seed holds no item alike of,
/// either is refused `EMBEDDED_REJECTED`, writing nothing, and the field shows the other writer's
/// value.
fn unlands(red: &mut Vec<String>) {
    const LATE: &[i64] = &[1, 2, 4];
    const GONE: &[i64] = &[2];
    const STRAY: &[i64] = &[2, 4];
    let inserts: [&[i64]; 3] = [&[1, 2, 3], &[1, 3, 2], &[3, 1, 2]];
    let mut cases: Vec<Unlanded<'_>> = Vec::new();
    for late in [None, Some(LATE), Some(GONE)] {
        cases.extend(inserts.iter().map(|wrote| (false, late, *wrote)));
    }
    cases.extend(inserts.iter().map(|wrote| (true, None, *wrote)));
    cases.extend([
        (false, Some(LATE), &[2, 3][..]),
        (false, Some(GONE), &[2, 3][..]),
        (false, Some(GONE), &[1][..]),
        (false, Some(STRAY), &[2, 3][..]),
        (false, Some(STRAY), &[1, 3, 2][..]),
        (false, Some(STRAY), &[1, 2, 3][..]),
    ]);
    let row: BTreeSet<i64> = BTreeSet::from([1, 2]);
    for (stale, late, wrote) in cases {
        let line = unlanded(stale, late, wrote).unwrap_or_else(
            |failed| json!({ "held": "unlanded", "kind": "list", "stale": stale, "late": late, "wrote": wrote, "failed": failed }),
        );
        println!("{line}");
        let after: Vec<i64> = line
            .get("after")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |items| {
                items.iter().filter_map(Value::as_i64).collect()
            });
        let ours: BTreeSet<i64> = wrote.iter().copied().collect();
        let theirs: BTreeSet<i64> = late.unwrap_or(&[1, 2]).iter().copied().collect();
        let expected: BTreeSet<i64> = row
            .intersection(&ours)
            .copied()
            .filter(|item| theirs.contains(item))
            .chain(ours.difference(&row).copied())
            .chain(theirs.difference(&row).copied())
            .collect();
        let stray = theirs.difference(&row).next().is_some();
        let anchorless = wrote.windows(2).any(|pair| {
            matches!(pair, [anchor, item] if !row.contains(item) && row.contains(anchor) && !theirs.contains(anchor))
        });
        let dropped = row
            .iter()
            .any(|item| !theirs.contains(item) && !ours.contains(item));
        if stray && (anchorless || dropped) {
            let shown: Vec<i64> = line
                .get("shown")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |items| {
                    items.iter().filter_map(Value::as_i64).collect()
                });
            if line.get("unpaired") != Some(&json!("Rejected"))
                || line.get("waited") != Some(&Value::Bool(true))
                || late.is_none_or(|late| shown != late)
            {
                red.push(format!(
                    "kinds list unlanded (stray, wrote {wrote:?}): a write naming an item the other writer removed is not refused unpaired"
                ));
            }
            continue;
        }
        let held: BTreeSet<i64> = after.iter().copied().collect();
        let order: Vec<i64> = after
            .iter()
            .copied()
            .filter(|item| ours.contains(item))
            .collect();
        let kept: Vec<i64> = wrote
            .iter()
            .copied()
            .filter(|item| expected.contains(item))
            .collect();
        let clean = line.get("refused") == Some(&Value::Null)
            && line.get("waited") == Some(&Value::Bool(true))
            && line.get("asked") == Some(&Value::Bool(true))
            && after.len() == held.len()
            && held == expected
            && order == kept
            && line.get("shown") == line.get("after");
        if !clean {
            red.push(format!(
                "kinds list unlanded ({}, wrote {wrote:?}): a first write keyed against a seed the log never had",
                match (stale, late) {
                    (true, _) => "stale answer",
                    (false, Some(LATE)) => "late append",
                    (false, Some(STRAY)) => "stray",
                    (false, Some(_)) => "late removal",
                    (false, None) => "no answer",
                }
            ));
        }
    }
}

/// Each kind's rows: its growth rows at N and 10N, its typists' at the sizes [`typed`] names; a
/// kind the engine does not fold yet answers its refusal.
pub(super) fn run(red: &mut Vec<String>, only: Option<&str>) {
    if let Some(name) = only {
        if name == "nested" {
            nests(red);
            return;
        }
        isolate(red, &[name]);
        alone(red, name);
        if matches!(name, "text" | "rich" | "list") {
            rekeys(red, name);
        }
        if name == "list" {
            unlands(red);
            reseeds(red);
            retracts(red);
        }
        if name == "set" {
            splits(red);
        }
        return;
    }
    for landing in [
        Arrival::WithStatus,
        Arrival::BeforeStatus,
        Arrival::BeforeAnswer,
        Arrival::InAnswer,
    ] {
        let line = counted(landing).unwrap_or_else(|refused| {
            json!({ "held": "kinds", "kind": "count", "case": landing.name(), "refused": refused })
        });
        println!("{line}");
        if line.get("doubled") != Some(&json!(0)) || line.get("pending") != Some(&json!(false)) {
            red.push(format!(
                "kinds count: a folded difference shown twice or kept pending, {}",
                landing.name()
            ));
        }
    }
    raw(red);
    crowded(red);
    unlands(red);
    reseeds(red);
    retracts(red);
    isolate(
        red,
        &["text", "rich", "list", "tree", "map", "set", "count"],
    );
    for (name, late, lazy) in [
        ("text", false, false),
        ("rich", false, false),
        ("rich", true, false),
        ("rich", true, true),
        ("list", true, false),
        ("list", true, true),
        ("tree", true, false),
        ("tree", true, true),
    ] {
        for keystrokes in typed(name) {
            let line = shared(name, keystrokes, late, lazy).unwrap_or_else(
                |refused| json!({ "held": "kinds", "kind": name, "writers": 2, "late": late, "lazy": lazy, "keystrokes": keystrokes, "refused": refused }),
            );
            println!("{line}");
            let clean = ["duplicated", "resurrected", "lost"]
                .iter()
                .all(|key| line.get(*key) == Some(&json!(0)))
                && line.get("apart") == Some(&Value::Bool(false));
            if !clean {
                red.push(format!(
                    "kinds {name} two writers: a char lost, duplicated or resurrected, devices apart, or a refusal"
                ));
            }
        }
    }
    for name in ["text", "rich", "list", "tree", "map", "set", "count"] {
        alone(red, name);
    }
    for name in ["text", "rich", "list"] {
        rekeys(red, name);
    }
    splits(red);
    nests(red);
}

/// A lone writer's rows of kind `name` at N and 10N: red where a count per write grows past 3x (the
/// refold bytes counted on the writes, each jump's landing apart, a jump with no re-key's by the
/// bytes of the documents it landed, and one with a re-key's by the re-key, which [`rekeys`]
/// bounds), a reopen reads another value, or a clean jump moved what the device wrote. A jump's
/// landing is bounded by what it moved, not counted by the jump: the chunk a lone writer's jump
/// lands grows with the field until the deployment's bound cuts it.
fn alone(red: &mut Vec<String>, name: &str) {
    let (writes, period) = lone(name);
    let rows =
        row(name, writes, period).and_then(|small| Ok((small, row(name, writes * 10, period)?)));
    let (small, large) = match rows {
        Ok(rows) => rows,
        Err(refused) => {
            println!(
                "{}",
                json!({ "held": "kinds", "kind": name, "refused": refused })
            );
            if name == "text" {
                red.push(format!("kinds {name}: {refused}"));
            }
            return;
        }
    };
    println!("{small}\n{large}");
    super::held::grown(
        red,
        &format!("kinds {name}"),
        &small,
        &large,
        &[
            "recordsWritten/write",
            "bytesWritten/write",
            "folds/write",
            "foldBytes/write",
            "refoldBytes/write",
            "landBytes/landedByte",
            "reopenFolds/write",
            "storedBytes/write",
        ],
    );
    for line in [&small, &large] {
        if line.get("same") != Some(&Value::Bool(true)) {
            red.push(format!(
                "kinds {name}: a reopen read other than the live field"
            ));
        }
        if line.get("jumpedWrong") != Some(&json!(0)) {
            red.push(format!(
                "kinds {name}: a clean jump moved the value the device wrote"
            ));
        }
    }
}

/// An object of the row's items, `v` its value, its `_id` where `id` names one.
fn object(id: Option<&value::Value>, v: i64) -> value::Value {
    let mut item = Object::with_capacity(2);
    if let Some(id) = id {
        item.insert("_id", id.clone());
    }
    item.insert("v", value::Value::Int64(v));
    value::Value::Object(item)
}

/// The `v` of each item of a list of objects, or of each node of a tree as it reads flat.
fn vs(value: &value::Value) -> Vec<i64> {
    let value::Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            value::Value::Object(fields) => match fields.get("v") {
                Some(value::Value::Int64(v)) => Some(*v),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// A device of the field at `index` writes `write` of what the heads hold, its records folded
/// by the deployment: the heads after.
fn wrote(
    hosted: &mut Hosted,
    kind: &Kind,
    heads: Vec<(Vec<String>, Head)>,
    index: u32,
    writes: &[&dyn Fn(&value::Value) -> value::Value],
) -> Out<Vec<(Vec<String>, Head)>> {
    let tie = super::world::TIE ^ u64::from(index);
    hosted.name(index, tie);
    let mut device = Containers::empty(kind.clone()).map_err(held)?;
    device.tie = tie;
    device.ack(0, 0);
    if !heads.is_empty() {
        device.jump(heads.clone(), Some(index)).map_err(held)?;
    }
    let mut out = heads;
    for write in writes {
        let read = device.read().map_err(held)?;
        device
            .write(&write(&read), device.sequence, 0, Mutation::default())
            .map_err(held)?;
        device.mint(usize::MAX);
        let records: Vec<(u32, i64, Vec<Edited>)> = device
            .send(usize::MAX)
            .into_iter()
            .map(|(counter, edits)| (index, counter, edits))
            .collect();
        out = merged(vec![out, hosted.fold(&records)?]);
    }
    Ok(out)
}

/// docs/spec/fields/log.yaml, Unlanded: a field of objects, a list or a tree, that writer 1
/// started with one item, and a third device that seeds from the row and writes one item past
/// it, then another, while writer 4 placed what its seed never held: an item after it, or a tree
/// node and a child under that node. The started answer's landing keys the records again on the
/// log: each item writer 4 placed goes into the outside write under the id the log holds it by,
/// the outside write minting none, and the device's own items keep the ids it wrote them under.
/// Red when the landing fails, which leaves the answer taken and the records waiting for good, or
/// when a record is refused: each must go and the deployment admit it, each item once.
#[expect(
    clippy::too_many_lines,
    reason = "one row of the gate, its three writers and the answer that ends the wait"
)]
fn objects(tree: bool) -> Out<Value> {
    const NAME: &str = "items";
    let kind = if tree {
        Kind::Tree(Box::new(Kind::Map(Vec::new())))
    } else {
        Kind::List(Box::new(Kind::Map(Vec::new())))
    };
    let born = Containers::empty(kind.clone()).map_err(held)?;
    let mut hosted = Hosted::new(&born);
    let mut hasher = value::Hasher::new(value::Domain::PLAIN);
    hasher.value(&value::Value::Array(Vec::new()));
    let digest = value::Hex::encode(&hasher.finish());
    let adopted = sequence::Writer::adopt(NAME, (0, ""), digest.get(..32).unwrap_or(&digest));
    hosted.name(0, adopted.tie());
    let first = |_: &value::Value| value::Value::Array(vec![object(None, 1)]);
    let heads = wrote(&mut hosted, &kind, Vec::new(), 1, &[&first])
        .map_err(|failed| format!("writer 1: {failed}"))?;
    let mut row = Containers::empty(kind.clone()).map_err(held)?;
    row.jump(heads.clone(), None).map_err(held)?;
    let rendered = row.read().map_err(held)?;
    let own = writer(3);
    hosted.name(3, own.tie());
    let appended = |read: &value::Value, v: i64| {
        let mut items = match read {
            value::Value::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        items.push(object(None, v));
        value::Value::Array(items)
    };
    let nested = |read: &value::Value| {
        let mut items = match read {
            value::Value::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        let parent = items.last().and_then(|item| match item {
            value::Value::Object(fields) => fields.get("_id").cloned(),
            _ => None,
        });
        let mut child = Object::with_capacity(2);
        if let Some(parent) = parent {
            child.insert("parent", parent);
        }
        child.insert("v", value::Value::Int64(5));
        items.push(value::Value::Object(child));
        value::Value::Array(items)
    };
    let late = |read: &value::Value| appended(read, 4);
    let heads = wrote(&mut hosted, &kind, heads, 4, &[&late])
        .map_err(|failed| format!("writer 4: {failed}"))?;
    if tree {
        wrote(&mut hosted, &kind, heads, 5, &[&nested])
            .map_err(|failed| format!("writer 5: {failed}"))?;
    }
    let moved = Page {
        row: Some(Version {
            counter: u64::from(hosted.version),
            nonce: 7,
        }),
        digest: 2,
    };
    let mut fields = Fields::new();
    let mut device = Held::new(own);
    let mut seeded = Field::seed(&kind, Some(&rendered), NAME).map_err(held)?;
    seeded.write_as(own).map_err(held)?;
    let mut counters = Vec::new();
    for v in [3, 6] {
        let version = seeded.sequence();
        let read = seeded.read().map_err(held)?;
        counters.push(
            seeded
                .write(
                    &appended(&read, v),
                    version,
                    (0, Mutation::default()),
                    &mut || Ok(true),
                )
                .map_err(|failed| format!("device write {v}: {failed}"))?
                .ok_or("a record")?,
        );
    }
    fields.insert(NAME.to_owned(), seeded);
    let waited = !device
        .keys(&mut fields, NAME, None, false)
        .map_err(|e| e.to_string())?;
    let answer = Transition {
        ts: 3,
        chunks: vec![(NAME.to_owned(), listed(&hosted, moved)?)],
        ..Transition::default()
    };
    let settled = match device.transition(&mut fields, answer) {
        Ok(settled) => settled,
        Err(failed) => {
            return Ok(json!({
                "held": "objects", "tree": tree, "waited": waited, "landed": false, "failed": failed.to_string(),
            }));
        }
    };
    let refused: Vec<i64> = settled
        .iter()
        .filter_map(|settled| match settled {
            Settled::Refused { counter, .. } => Some(*counter),
            Settled::Folded { .. } | Settled::Replaced { .. } => None,
        })
        .collect();
    let keyed = device
        .keys(&mut fields, NAME, None, false)
        .map_err(|e| e.to_string())?;
    let going: Vec<i64> = counters
        .iter()
        .copied()
        .filter(|counter| !refused.contains(counter))
        .collect();
    let mut cursor = None;
    let mut fence = false;
    for counter in &going {
        fence |= device
            .minted(&mut fields, NAME, *counter, &mut cursor)
            .map_err(|e| e.to_string())?
            .2;
    }
    let entries: Vec<(String, i64)> = going
        .iter()
        .map(|counter| (NAME.to_owned(), *counter))
        .collect();
    let shown = fields
        .get_mut(NAME)
        .ok_or("a field")?
        .read()
        .map_err(held)?;
    let (admitted, after) = if entries.is_empty() {
        (None, Vec::new())
    } else {
        let call = device
            .fly(&mut fields, &entries, fence)
            .map_err(|e| e.to_string())?;
        let records: Vec<(u32, i64, Vec<Edited>)> = call
            .records
            .iter()
            .map(|(_, counter, edits)| (3, *counter, edits.clone()))
            .collect();
        match hosted.fold(&records) {
            Ok(folded) => {
                let mut probe = Containers::empty(kind).map_err(held)?;
                probe.jump(merged(vec![folded]), None).map_err(held)?;
                (Some(Value::Null), vs(&probe.read().map_err(held)?))
            }
            Err(refusal) => (Some(json!(refusal)), Vec::new()),
        }
    };
    Ok(json!({
        "held": "objects",
        "tree": tree,
        "waited": waited,
        "landed": true,
        "keyed": keyed,
        "refused": refused,
        "shown": vs(&shown),
        "admitted": admitted,
        "after": after,
        "duplicated": after.len().saturating_sub(after.iter().collect::<BTreeSet<_>>().len()),
    }))
}

/// [`objects`] for a list and a tree.
fn reseeds(red: &mut Vec<String>) {
    for tree in [false, true] {
        let line = objects(tree)
            .unwrap_or_else(|failed| json!({ "held": "objects", "tree": tree, "failed": failed }));
        println!("{line}");
        let landed = line.get("landed") == Some(&Value::Bool(true))
            && line.get("waited") == Some(&Value::Bool(true))
            && line.get("keyed") == Some(&Value::Bool(true));
        let refused = line
            .get("refused")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let after: BTreeSet<i64> = line
            .get("after")
            .and_then(Value::as_array)
            .map_or_else(BTreeSet::new, |items| {
                items.iter().filter_map(Value::as_i64).collect()
            });
        let expected = if tree {
            BTreeSet::from([1, 3, 4, 5, 6])
        } else {
            BTreeSet::from([1, 3, 4, 6])
        };
        let clean = landed
            && refused == 0
            && line.get("admitted") == Some(&Value::Null)
            && line.get("duplicated") == Some(&json!(0))
            && after == expected
            && line.get("shown") == line.get("after");
        if !clean {
            red.push(format!(
                "kinds {} reseed: a first write keyed on a seed the log grew past since",
                if tree { "tree" } else { "list of objects" }
            ));
        }
    }
}

/// docs/spec/fields/log.yaml, Prepared and Unlanded: a list the device seeded from its row `[1]`
/// while the field stands unstarted, two records written on it, `[1, 2]` and then `[1, 2, 3]`, the
/// second's insert placed after the first's item, and one push carrying both. The deployment
/// answers the first retracted and runs the second at head, its row `[1, 2]`, the field still
/// bare; a transition names that row, and the release of the first record's rows follows with no
/// transition after it. Red unless the second folds, the first stays shown until the release and
/// leaves at it, and the view then shows the deployment's row (Principle 4).
#[expect(
    clippy::too_many_lines,
    reason = "one field's push, answer, transition and release in the order they land"
)]
fn retracted_bare() -> Out<Value> {
    const NAME: &str = "items";
    let kind = Kind::List(Box::new(Kind::Value));
    let list = |items: &[i64]| {
        value::Value::Array(items.iter().copied().map(value::Value::Int64).collect())
    };
    let own = writer(3);
    let mut fields = Fields::new();
    let mut device = Held::new(own);
    let mut seeded = Field::seed(&kind, Some(&list(&[1])), NAME).map_err(held)?;
    seeded.write_as(own).map_err(held)?;
    let seed = Page {
        row: None,
        digest: storage::held::digest(&list(&[1])),
    };
    fields.insert(NAME.to_owned(), seeded);
    device.hold(NAME);
    device
        .transition(
            &mut fields,
            Transition {
                ts: 1,
                pages: vec![(NAME.to_owned(), seed)],
                chunks: vec![(
                    NAME.to_owned(),
                    Chunks::Unstarted {
                        page: seed,
                        own: None,
                    },
                )],
                ..Transition::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let mut counters = Vec::new();
    for items in [&[1, 2][..], &[1, 2, 3][..]] {
        let field = fields.get_mut(NAME).ok_or("a list")?;
        let version = field.sequence();
        counters.push(
            field
                .write(&list(items), version, (0, Mutation::default()), &mut || {
                    Ok(true)
                })
                .map_err(held)?
                .ok_or("a record")?,
        );
    }
    let call = flown(&mut device, &mut fields, NAME, &counters)?;
    let carried = call.records.len();
    let row = list(&[1, 2]);
    let ran = Page {
        row: None,
        digest: storage::held::digest(&row),
    };
    let read = |fields: &mut Fields| -> Out<Vec<i64>> {
        Ok(items(
            &fields.get_mut(NAME).ok_or("a list")?.read().map_err(held)?,
        ))
    };
    let answered = device.answer(
        &mut fields,
        Answer::Ran {
            ts: 2,
            verdicts: vec![Verdict::Retracted, Verdict::Applied],
            chunks: vec![(
                NAME.to_owned(),
                Chunks::Unstarted {
                    page: ran,
                    own: None,
                },
            )],
        },
    );
    let settled = match answered {
        Ok(settled) => settled,
        Err(failed) => {
            return Ok(json!({
                "held": "retracted bare", "carried": carried, "failed": failed.to_string(),
            }));
        }
    };
    let folded: Vec<i64> = settled
        .iter()
        .filter_map(|settled| match settled {
            Settled::Folded { counter, .. } => Some(*counter),
            Settled::Refused { .. } | Settled::Replaced { .. } => None,
        })
        .collect();
    let answered = read(&mut fields)?;
    device
        .transition(
            &mut fields,
            Transition {
                ts: 3,
                pages: vec![(NAME.to_owned(), ran)],
                rows: vec![(NAME.to_owned(), ran.digest, row.clone())],
                ..Transition::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let transitioned = read(&mut fields)?;
    device.retract(&mut fields, 3).map_err(|e| e.to_string())?;
    let released = read(&mut fields)?;
    Ok(json!({
        "held": "retracted bare",
        "carried": carried,
        "second": counters.get(1),
        "folded": folded,
        "answered": answered,
        "transitioned": transitioned,
        "released": released,
        "row": items(&row),
        "pending": fields.get(NAME).is_some_and(Field::pending),
    }))
}

/// [`retracted_bare`]: red when the push fails, carries not both records, folds other than the
/// second, drops the first from the view before its release, or leaves the view apart from the
/// deployment's row once released.
fn retracts(red: &mut Vec<String>) {
    let line = retracted_bare()
        .unwrap_or_else(|failed| json!({ "held": "retracted bare", "failed": failed }));
    println!("{line}");
    let clean = line.get("failed").is_none()
        && line.get("carried") == Some(&json!(2))
        && line
            .get("folded")
            .zip(line.get("second"))
            .is_some_and(|(folded, second)| *folded == json!([second]))
        && line.get("answered") == Some(&json!([1, 2, 3]))
        && line.get("transitioned") == Some(&json!([1, 2, 3]))
        && line.get("released") == Some(&json!([1, 2]))
        && line.get("pending") == Some(&json!(false));
    if !clean {
        red.push(
            "kinds list retracted bare: a released record leaves the view apart from the row"
                .to_owned(),
        );
    }
}

/// A list of objects whose `t` is a text, each item's text a container of its own
/// (docs/spec/fields/kinds.yaml, Composed): two devices put items, drop them and type into their
/// texts offline, a call of each folded every 16 steps and installed as a clean jump, then the
/// first device's field flushed to its store and opened again. Red unless the devices converge,
/// every char typed into an item no device dropped shows, neither they nor the deployment hold a
/// dropped item's text past the round that dropped it, and the reopened field reads what it held.
#[expect(
    clippy::too_many_lines,
    reason = "one row of the gate, its two writers, rounds and reopen"
)]
fn nested(keystrokes: usize) -> Out<Value> {
    let kind = Kind::List(Box::new(Kind::Map(vec![("t".to_owned(), Kind::Text)])));
    let mut random = Random::new(31);
    let mut devices = [
        Containers::empty(kind.clone()).map_err(held)?,
        Containers::empty(kind.clone()).map_err(held)?,
    ];
    let mut hosted = Hosted::new(&devices[0]);
    for (writer, device) in (1_u64..).zip(devices.iter_mut()) {
        device.tie = super::world::TIE ^ writer;
        device.ack(0, 0);
    }
    let mut next = 0_u32;
    let (mut typed, mut dropped) = (BTreeMap::new(), BTreeSet::new());
    let id_of = |object: &Object, writer: usize| match object.get("_id") {
        Some(value::Value::String(id)) => {
            Some(id.replace("d4294967295.", &format!("d{}.", writer + 1)))
        }
        _ => None,
    };
    for step in 0..keystrokes + 32 {
        if step < keystrokes {
            let at = random.below(2);
            let device = devices.get_mut(at).ok_or("a device")?;
            let version = device.sequence;
            let value::Value::Array(mut items) = device.read().map_err(held)? else {
                return Err("nested: a list read as no array".to_owned());
            };
            let pick = random.below(10);
            if items.is_empty() || pick < 2 {
                let mut object = Object::with_capacity(1);
                object.insert("t", value::Value::String(String::new()));
                items.insert(random.below(items.len() + 1), value::Value::Object(object));
            } else if pick < 3 {
                if let value::Value::Object(object) = items.remove(random.below(items.len()))
                    && let Some(id) = id_of(&object, at)
                {
                    dropped.insert(id);
                }
            } else {
                let place = random.below(items.len());
                let Some(value::Value::Object(object)) = items.get_mut(place) else {
                    return Err("nested: an item read as no object".to_owned());
                };
                let mut text: Vec<char> = match object.get("t") {
                    Some(value::Value::String(text)) => text.chars().collect(),
                    _ => Vec::new(),
                };
                let char = char::from_u32(0x1_0000 + next).ok_or("a char")?;
                next += 1;
                text.insert(random.below(text.len() + 1), char);
                if let Some(id) = id_of(object, at) {
                    typed.insert(char, id);
                }
                object.insert("t", value::Value::String(text.into_iter().collect()));
            }
            device
                .write(&value::Value::Array(items), version, 0, Mutation::default())
                .map_err(held)?;
        }
        if step % 16 != 15 {
            continue;
        }
        let mut sent = Vec::new();
        for (writer, device) in (1_u32..).zip(devices.iter_mut()) {
            device.mint(usize::MAX);
            for (counter, edits) in device.send(usize::MAX) {
                sent.push((writer, counter, edits));
            }
        }
        let heads = hosted.fold(&sent)?;
        for (writer, device) in (1_u32..).zip(devices.iter_mut()) {
            device.jump(heads.clone(), Some(writer)).map_err(held)?;
            for (who, counter, _) in &sent {
                if *who == writer {
                    device.forget(Dot::own(*counter));
                }
            }
            device.freshen().map_err(held)?;
            let sequence = device.sequence;
            device.ack(0, sequence);
        }
    }
    let [first, second] = &mut devices;
    let (one, two) = (first.read().map_err(held)?, second.read().map_err(held)?);
    let standing: BTreeSet<String> = match &one {
        value::Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                value::Value::Object(object) => match object.get("_id") {
                    Some(value::Value::String(id)) => Some(format!("${id}")),
                    _ => None,
                },
                _ => None,
            })
            .collect(),
        _ => BTreeSet::new(),
    };
    let stale = |addresses: &mut dyn Iterator<Item = &Vec<String>>| {
        addresses
            .filter(|address| {
                address
                    .iter()
                    .find(|key| key.starts_with('$'))
                    .is_some_and(|key| !standing.contains(key))
            })
            .count()
    };
    let shown: BTreeSet<char> = match &one {
        value::Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                value::Value::Object(object) => match object.get("t") {
                    Some(value::Value::String(text)) => Some(text.chars()),
                    _ => None,
                },
                _ => None,
            })
            .flatten()
            .collect(),
        _ => BTreeSet::new(),
    };
    let lost = typed
        .iter()
        .filter(|(char, id)| !dropped.contains(*id) && !shown.contains(char))
        .count();
    let held_texts =
        |device: &Containers| stale(&mut device.containers.values().map(|held| &held.address));
    let (texts, others) = (held_texts(first), held_texts(second));
    let dir = std::env::temp_dir().join("bench-held-kinds-nested");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let at = FieldAt::new("notes", "notes|row", "nested");
    let store = super::held::opened(&db)?;
    let flush = first.flush().map_err(held)?;
    store.held().write(at, &flush).map_err(held)?;
    store.close().map_err(held)?;
    drop(store);
    let store = super::held::opened(&db)?;
    let stored = store
        .held()
        .read(at)
        .map_err(held)?
        .ok_or("no held field stored")?;
    let mut opened = Containers::open(kind, &stored).map_err(held)?;
    let reread = opened.read().map_err(held)?;
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&dir).ok();
    Ok(json!({
        "held": "nested",
        "keystrokes": keystrokes,
        "items": standing.len(),
        "typed": typed.len(),
        "lost": lost,
        "texts": texts,
        "otherTexts": others,
        "hostedTexts": stale(&mut hosted.addresses.iter()),
        "apart": one != two,
        "same": reread == one,
    }))
}

/// [`nested`] at 300 and 3000 keystrokes.
fn nests(red: &mut Vec<String>) {
    for keystrokes in [300, 3000] {
        let line = nested(keystrokes).unwrap_or_else(
            |refused| json!({ "held": "nested", "keystrokes": keystrokes, "refused": refused }),
        );
        println!("{line}");
        let clean = line.get("apart") == Some(&Value::Bool(false))
            && line.get("lost") == Some(&json!(0))
            && line.get("same") == Some(&Value::Bool(true))
            && ["texts", "otherTexts", "hostedTexts"]
                .iter()
                .all(|key| line.get(*key) == Some(&json!(0)));
        if !clean {
            red.push(format!(
                "kinds nested {keystrokes}: devices apart, a char lost, a dropped item's text held, or a reopen apart"
            ));
        }
    }
}
