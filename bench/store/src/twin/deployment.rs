//! The twin's deployment: the smallest stand-in that answers a device's frames. It stands in for
//! the chunked component's fold (`src/component/chunked/fold.ts`, `Folder.run`) run at once, in
//! commit order, at every push and every write from outside, and for the chunk query a device's
//! held field reads (`chunks.view`): the field's documents per container, folded under the
//! deployment's bound by the engine's Rust port (`sequence::chunk::fold`), each push's records
//! admitted as `Check` and `Head` admit them (a place or item another author minted, a tie the
//! dictionary does not give its index: `EMBEDDED_INVARIANT`) and receipted by writer and counter, so
//! a call sent again is answered from its receipts and folds nothing twice
//! (docs/spec/mutations/admission.yaml, Resend); a record of another seed than its counter's
//! receipt is answered `taken`, it and every later record of its call not run
//! (docs/spec/sync/reclaim.yaml, Taken).
//!
//! A push's replayed handler is drawn as the TypeScript oracle draws it (`history.ts`,
//! `decodeHandler`): one that writes its record's value is applied; one that writes more is folded
//! as its record's ops and then the correction to what it wrote, authored by the deployment under
//! the pusher's index (`chunked/head.ts`, `correct`), and answered replaced; one that kept what it
//! read logs its ops retracted, folding nothing, and is answered retracted
//! (docs/spec/fields/log.yaml, Prepared). A
//! top-level text starts as its seed under the bound
//! (`chunked/field.ts`, `Field.first`), every other kind adopts the row's value. A plain write
//! that moves a started field's row re-seeds it: the row's value laid as a first state past the
//! control, the answer naming that version `seeded`, and a call keyed against a version below it
//! committing nothing, answered rekeyed (docs/spec/fields/log.yaml, Reseeded, Flipped).
//!
//! It stands in for none of the deployment's own reads: no stale snapshot, no settle window. The
//! TypeScript oracle (`packages/embedded/bench/oracle`) drives those over the real component.

use std::collections::{BTreeMap, BTreeSet};

use std::rc::Rc;

use remote::held::{Chunks, Code, Delivery, Kept, Page, Pair, Shape, Verdict, Version};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{self as folds, Bound, Content, Edited, Fold, View};
use sequence::chunk::items::{Ids, ItemId};
use sequence::chunk::key::{Author, El, Inc, Run, Tie, Who};
use sequence::chunk::keyed::Slots;
use sequence::chunk::map::Map;
use sequence::chunk::op::{Followed, Landed, Op};
use sequence::chunk::rank::Rank;
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Text};
use sequence::chunk::values::Values;
use sequence::{Kind, Writer};
use storage::held::{Containers, Docs, Head, Mutation, Written};
use value::{Value, Writer as Bytes};

use super::Out;
use super::later::Later;

/// A pushed record: its field, its counter and its ops.
type Pushed = (String, i64, Vec<Edited>);

/// Each record's ops as its fold applied them, by record and edit.
type Applied = BTreeMap<(usize, usize), Vec<Op>>;

/// The deployment's bound on a chunk (`chunked/container.ts`, `BOUND`), which a device's held
/// field folds a followed record under too.
const BOUND: Bound = storage::held::BOUND;

/// The dictionary index of the first write from outside the replicated functions: each is its
/// own writer, as each server mutation's run is, under an index no device holds, which a history
/// of more than `OUTSIDE` writers reaches.
const OUTSIDE: u32 = 100;

/// The dictionary indexes of the two members an ahead pair writes under, past every band a device's
/// or an outside writer's is drawn from (docs/spec/sync/peers.yaml, Ahead).
const AHEAD: u32 = 5_000;

/// The dictionary index of the first re-seed's adoption, past every band another writer's index
/// is drawn from (docs/spec/fields/log.yaml, Reseeded).
const ADOPTED: u32 = 10_000;

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
pub(super) fn held(error: storage::StorageError) -> String {
    error.to_string()
}

/// A record as a call carries it: its writer's index, its counter, its rows, and the rank its
/// rows fold at, none for an unframed record.
pub(super) type Record = (u32, i64, Vec<Edited>, Option<Rank>);

/// One edit of a fold's record, by its record and edit position, as one container folds it.
type Edit<'a> = ((usize, usize), u32, i64, &'a Edited, Option<Rank>);

pub(super) struct Deployment {
    kind: Kind,
    /// The row's value: the seed until the field starts, the head's render after.
    pub value: Value,
    started: bool,
    /// docs/spec/fields/log.yaml, Raw: an outside write of a value the kind does not take, which
    /// the field adopted whole, its containers standing as the last value of its kind left them.
    raw: Option<Value>,
    /// The digest of the value the field started from, which a pair keyed on another seed runs
    /// at head against, as the deployment's `Head.moved` does.
    first: Option<u128>,
    addresses: Vec<Vec<String>>,
    contents: Vec<Content>,
    kinds: Vec<Kind>,
    docs: Vec<Docs>,
    next: Inc,
    /// Commits: one a push or an outside write.
    pub version: u32,
    maps: Vec<Map>,
    /// The dictionary: each index's writer.
    writers: BTreeMap<u32, Writer>,
    /// The writers a fold gave their index, which a chunk answer names.
    named: BTreeSet<u32>,
    /// Each record's verdict and seed, by its writer's tie and counter: the component keys
    /// receipts by replica, whichever index the field gave it, and by push.
    receipts: BTreeMap<(Tie, i64), (Verdict, u64, Vec<Edited>)>,
    /// The receipt of the call that inserted the row with the field bare: its writer's tie, its
    /// records' counters and its answer, unstarted with the index the judge gave the pusher,
    /// which a resend of any of them is answered with again (docs/spec/sync/reclaim.yaml,
    /// Resent).
    pub born: Option<(Tie, Vec<i64>, Chunks)>,
    /// The counter of the last call's record answered `taken`.
    pub taken: Option<i64>,
    /// Each writer's newest record the field folded, which a chunk answer names
    /// (docs/spec/sync/reclaim.yaml, Ahead).
    newest: BTreeMap<u32, i64>,
    /// The same by writer, whichever index the judge logged it under (docs/spec/fields/log.yaml,
    /// Born): what a status of the writer shows admitted.
    written: BTreeMap<Tie, i64>,
    /// Writes from outside so far.
    outside: u32,
    /// Each pusher's next correction offset under the deployment's author.
    corrected: BTreeMap<u32, i64>,
    /// Records folded, and folds a receipt answered instead.
    pub folded: u64,
    pub receipted: u64,
    /// Records answered replaced and retracted.
    pub replaced: u64,
    pub retracted: u64,
    /// Records keyed on a seed of a value the row no longer held when their push came, run at
    /// head (docs/spec/fields/log.yaml, Outrun); and each such record by its writer's index.
    pub moved: u64,
    pub unkeyed: BTreeSet<(u32, i64)>,
    /// Records answered from a receipt of their seed whose held rows they minted again, each
    /// answered with the receipt's rows (docs/spec/mutations/admission.yaml, Reminted).
    pub reminted: u64,
    /// docs/spec/fields/log.yaml, Follow: each version's fold as a follower takes it.
    kept: Vec<(u32, Folded)>,
    /// docs/spec/fields/log.yaml, Reseeded
    seeded: Option<u32>,
}

/// What a call commits: its records' verdicts, or nothing, rolled back whole
/// (docs/spec/fields/log.yaml, Flipped).
pub(super) enum Called {
    Ran(Vec<Verdict>),
    Rekeyed,
}

impl Called {
    /// The verdicts of a call no re-seed can reach.
    pub(super) fn ran(self) -> Out<Vec<Verdict>> {
        match self {
            Self::Ran(verdicts) => Ok(verdicts),
            Self::Rekeyed => Err("a call rekeyed with no re-seed".to_owned()),
        }
    }
}

/// How the deployment judges a record (docs/spec/fields/log.yaml, Refused).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Judge {
    /// Run as its handler says.
    Runs,
    /// Its handler threw: refused in its push's answer.
    Refused,
}

/// A version's fold as a follower takes it: kept, or not, for it numbered a document, the version
/// folded more than once (docs/spec/fields/merge.yaml, Floor) or an op did not take effect whole
/// (docs/spec/fields/log.yaml, Follow).
#[derive(Clone)]
enum Folded {
    Kept(Kept),
    Unkept,
}

/// What a replayed handler leaves: its record's value, another the twin draws over what the
/// record's ops render, or what it read.
#[derive(Clone, Copy)]
pub(super) enum Ran {
    As,
    More,
    Kept,
}

impl Deployment {
    pub(super) fn new(kind: Kind, value: Value) -> Self {
        Self {
            kind,
            value,
            started: false,
            raw: None,
            first: None,
            addresses: Vec::new(),
            contents: Vec::new(),
            kinds: Vec::new(),
            docs: Vec::new(),
            next: 0,
            version: 0,
            maps: Vec::new(),
            writers: BTreeMap::new(),
            named: BTreeSet::new(),
            receipts: BTreeMap::new(),
            born: None,
            taken: None,
            reminted: 0,
            newest: BTreeMap::new(),
            written: BTreeMap::new(),
            outside: 0,
            corrected: BTreeMap::new(),
            folded: 0,
            receipted: 0,
            replaced: 0,
            retracted: 0,
            moved: 0,
            unkeyed: BTreeSet::new(),
            kept: Vec::new(),
            seeded: None,
        }
    }

    /// Whether the field has a first state.
    pub(super) const fn started(&self) -> bool {
        self.started
    }

    /// The digest of the value the field was born from, once it started.
    pub(super) const fn first(&self) -> Option<u128> {
        self.first
    }

    /// The field's first state, the seed of the row's value (docs/spec/fields/merge.yaml, Born),
    /// its adoption at the index past every one its items' `_id`s name.
    pub(super) fn start(&mut self) -> Out<()> {
        if self.started {
            return Ok(());
        }
        self.first = Some(storage::held::digest(&self.value));
        if matches!(self.kind, Kind::Text) {
            self.born()?;
            self.started = true;
            self.version += 1;
            self.kept.clear();
            self.value = self.render()?;
            return Ok(());
        }
        let born = Containers::seed(self.kind.clone(), &self.value).map_err(held)?;
        self.next = born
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
        self.addresses = born
            .containers
            .values()
            .map(|held| held.address.clone())
            .collect();
        self.contents = born.containers.values().map(|held| held.content).collect();
        self.kinds = born
            .containers
            .values()
            .map(|held| held.kind.clone())
            .collect();
        self.docs = born
            .containers
            .values()
            .map(|held| held.head.clone())
            .collect();
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        hasher.value(&self.value);
        let digest = value::Hex::encode(&hasher.finish());
        let adopted = Writer::adopt((0, ""), digest.get(..32).unwrap_or(&digest));
        self.writers.insert(
            sequence::chunk::fold::reserve(&self.kind, &self.value),
            adopted,
        );
        self.started = true;
        self.version += 1;
        self.kept.clear();
        Ok(())
    }

    /// A text's first state: the row's text at offsets `0..n` of run `[Inc(i)]`, `i` one past
    /// the field's counter, cut by the fold's own re-key under the bound, as `Field.seed` and a
    /// device's `Chars::seed` build it.
    fn born(&mut self) -> Out<()> {
        let text = match &self.value {
            Value::String(text) => text.as_str(),
            _ => "",
        };
        let inc = self.next + 1;
        let run: Run = Rc::from([El::inc(inc)].as_slice());
        let segs = if text.is_empty() {
            Vec::new()
        } else {
            vec![Seg::new(run, 0, text.to_owned())]
        };
        let chunk = Chunk::new(inc, Text::new(segs));
        let chars = u32::try_from(chunk.text.chars()).map_err(|e| e.to_string())?;
        let router = Router::new(vec![Entry {
            inc,
            version: 0,
            chars,
        }]);
        let empty = Containers::empty(Kind::Text).map_err(held)?;
        let mut reader = Docs::default();
        reader.chunks.insert(inc, chunk);
        let maps = reader.maps.clone();
        let mut fold = Fold::new(Content::Text, router, &maps, &mut reader);
        fold.chunk(inc).map_err(|e| e.to_string())?;
        let mut next = inc;
        let folded = fold
            .finish(&BOUND, &mut next, 0)
            .map_err(|e| e.to_string())?;
        let mut docs = Docs {
            router: folded.router,
            ..Docs::default()
        };
        for map in folded.maps {
            docs.maps.insert(map.clone());
            self.maps.push(map);
        }
        for chunk in folded.chunks {
            docs.chunks.insert(chunk.inc, chunk);
        }
        self.next = next;
        self.addresses = empty
            .containers
            .values()
            .map(|held| held.address.clone())
            .collect();
        self.contents = empty.containers.values().map(|held| held.content).collect();
        self.kinds = empty
            .containers
            .values()
            .map(|held| held.kind.clone())
            .collect();
        self.docs = vec![docs];
        Ok(())
    }

    /// The index the deployment's judge gives the pusher of a field born in its call, which no
    /// dictionary indexes: one past the first state's adoption, itself past every index the row's
    /// `_id`s name (`chunked/head.ts`, `Head.open`; docs/spec/fields/log.yaml, Born).
    pub(super) fn unnamed(&self) -> u32 {
        sequence::chunk::fold::reserve(&self.kind, &self.value) + 1
    }

    /// The dictionary gives `index` to `writer`.
    pub(super) fn name(&mut self, index: u32, writer: Writer) {
        self.writers.insert(index, writer);
    }

    /// A push of the writer of tie `tie` that carries no record of the field, run and answered
    /// applied: its receipt holds its seed, so a copy's push at that counter is answered `taken`
    /// (docs/spec/sync/reclaim.yaml, Copies, Taken). The twin answers no such push `taken`: one
    /// meeting another seed's receipt is refused.
    pub(super) fn unrelated(&mut self, tie: Tie, push: i64, seed: u64) -> Out<()> {
        if self.receipts.contains_key(&(tie, push)) {
            return Err(format!("push {push} carrying no record meets a receipt"));
        }
        self.receipts
            .insert((tie, push), (Verdict::Applied, seed, Vec::new()));
        let written = self.written.entry(tie).or_default();
        *written = (*written).max(push);
        Ok(())
    }

    /// The push through which the writer of tie `tie` is decided, whichever index logged it.
    pub(super) fn written(&self, tie: Tie) -> Option<u64> {
        self.written
            .get(&tie)
            .and_then(|counter| u64::try_from(*counter).ok())
    }

    /// The page a device reads of the row: its version entry and digest.
    pub(super) fn page(&self) -> Page {
        if !self.started {
            return Page {
                row: None,
                digest: storage::held::digest(&self.value),
            };
        }
        Page {
            row: Some(Version {
                counter: u64::from(self.version),
                nonce: u64::from(self.version) + 1,
            }),
            digest: u128::from(self.version),
        }
    }

    /// The chunk answer the field's read gives the writer at `index`, as `writer`: with `since`,
    /// the control version the device last landed, only the chunks and the re-key maps a later
    /// fold wrote, a map only of an incarnation no router holds, and none at all at the current
    /// version or while the field stands raw, as the component's `Answers.chunks` does; a device
    /// at a version a re-seed replaced takes every chunk (docs/spec/fields/log.yaml, Reseeded).
    pub(super) fn chunks(&self, writer: Writer, index: u32, since: Option<u32>) -> Out<Chunks> {
        let since = since.filter(|since| self.seeded.is_none_or(|seeded| *since >= seeded));
        if !self.started {
            return Ok(Chunks::Unstarted {
                page: self.page(),
                own: None,
                value: None,
            });
        }
        if let Some(folds) = self.reached(since)? {
            super::growth::carry(
                folds
                    .iter()
                    .flat_map(|kept| &kept.followed.records)
                    .map(|landed| landed.edits.len())
                    .sum(),
            );
            return Ok(self.answer((writer, index), Delivery::Folds(folds)));
        }
        let mut containers = Vec::with_capacity(self.docs.len());
        let mut encoded = Vec::new();
        for (at, docs) in self.docs.iter().enumerate() {
            let mut shelves = Bytes::new();
            match self.contents.get(at) {
                Some(Content::Keyed) => docs.directory.write(&mut shelves),
                Some(Content::Marks) => {
                    docs.valued.write(&mut shelves);
                    Ok(())
                }
                _ => docs.index.write(&mut shelves),
            }
            .map_err(|e| e.to_string())?;
            let address = self.addresses.get(at).cloned().unwrap_or_default();
            let item = address.iter().any(|key| key.starts_with('$'));
            containers.push(Shape {
                address,
                router: docs.router.clone(),
                shelves: Some(shelves.finish()),
                docs: Vec::new(),
                maps: Vec::new(),
            });
            if self.raw.is_some() {
                continue;
            }
            let encoded = match containers.last_mut() {
                Some(shape) if item => &mut shape.docs,
                _ => &mut encoded,
            };
            for chunk in docs.chunks.values() {
                let written = docs
                    .router
                    .rank(chunk.inc)
                    .ok()
                    .and_then(|rank| docs.router.entries().get(rank))
                    .map_or(u32::MAX, |entry| entry.version);
                if since.is_some_and(|since| written <= since) {
                    continue;
                }
                super::growth::carry(
                    chunk.text.segs.len()
                        + chunk.items.as_ref().map_or(0, |items| items.list.len()),
                );
                encoded.push((chunk.inc, chunk.encode().map_err(|e| e.to_string())?));
            }
            for ids in docs.ids.values() {
                super::growth::carry(ids.entries.len());
                encoded.push((ids.number, ids.encode().map_err(|e| e.to_string())?));
            }
            for slots in docs.slots.values() {
                super::growth::carry(slots.entries.len());
                encoded.push((slots.number, slots.encode()));
            }
            for values in docs.values.values() {
                super::growth::carry(values.entries.len());
                encoded.push((values.number, values.encode()));
            }
        }
        Ok(self.answer(
            (writer, index),
            Delivery::Chunks {
                containers,
                docs: encoded,
                maps: if self.raw.is_some() || since == Some(self.version) {
                    Vec::new()
                } else {
                    self.maps
                        .iter()
                        .filter(|map| {
                            since.is_none_or(|since| map.at > since)
                                && self.docs.iter().all(|docs| !docs.router.holds(map.inc))
                        })
                        .cloned()
                        .collect()
                },
                retired: None,
                raw: self.raw.clone().map(Box::new),
            },
        ))
    }

    /// A started answer to the writer at `index`, as `writer`, landing `landing`.
    fn answer(&self, (writer, index): (Writer, u32), landing: Delivery) -> Chunks {
        Chunks::Started {
            control: Version {
                counter: u64::from(self.version),
                nonce: u64::from(self.version) + 1,
            },
            seed: self.first.unwrap_or_default(),
            seeded: self.seeded.map(|seeded| Version {
                counter: u64::from(seeded),
                nonce: u64::from(seeded) + 1,
            }),
            page: self.page(),
            writer,
            own: self.named.contains(&index).then_some(index),
            members: Vec::new(),
            folded: self.newest.get(&index).copied(),
            landing,
        }
    }

    /// docs/spec/fields/log.yaml, Follow: the folds that take version `since` to the field's, one
    /// a version; none where they do not reach it, or where a slot or a character is touched by two
    /// of them.
    fn reached(&self, since: Option<u32>) -> Out<Option<Vec<Kept>>> {
        let Some(folds) = self.chained(since) else {
            return Ok(None);
        };
        let mut later = Later::of(&self.kind);
        for landed in folds
            .iter()
            .rev()
            .flat_map(|kept| kept.followed.records.iter().rev())
        {
            if !later.leaves(landed).map_err(|e| e.to_string())? {
                return Ok(None);
            }
        }
        Ok(Some(folds))
    }

    fn chained(&self, since: Option<u32>) -> Option<Vec<Kept>> {
        let since = since.filter(|since| *since < self.version && self.raw.is_none())?;
        let from = self.kept.iter().position(|(at, _)| *at > since)?;
        let mut folds = Vec::new();
        let mut at = since;
        for (version, folding) in self.kept.get(from..)? {
            at += 1;
            match folding {
                Folded::Kept(kept) if *version == at => folds.push(kept.clone()),
                Folded::Kept(_) | Folded::Unkept => return None,
            }
        }
        (at == self.version).then_some(folds)
    }

    /// Every container's documents as one head an empty field jumps to.
    fn full(&self) -> Out<Vec<(Vec<String>, Head)>> {
        let fault = |refusal: value::Refusal| refusal.to_string();
        let mut heads = Vec::with_capacity(self.docs.len());
        for (at, docs) in self.docs.iter().enumerate() {
            let listed = matches!(self.contents.get(at), Some(Content::List | Content::Tree));
            let mut chunks = Vec::with_capacity(docs.chunks.len());
            for chunk in docs.chunks.values() {
                let bytes = chunk.encode().map_err(|e| e.to_string())?;
                chunks.push(
                    if listed {
                        Chunk::decode_list(&bytes, chunk.inc)
                    } else {
                        Chunk::decode(&bytes, chunk.inc)
                    }
                    .map_err(fault)?,
                );
            }
            let ids = docs
                .ids
                .values()
                .map(|ids| {
                    let bytes = ids.encode().map_err(|e| e.to_string())?;
                    Ids::decode(&bytes, ids.number).map_err(fault)
                })
                .collect::<Out<_>>()?;
            let slots = docs
                .slots
                .values()
                .map(|slots| Slots::decode(&slots.encode(), slots.number).map_err(fault))
                .collect::<Out<_>>()?;
            let values = docs
                .values
                .values()
                .map(|values| Values::decode(&values.encode(), values.number).map_err(fault))
                .collect::<Out<_>>()?;
            heads.push((
                self.addresses.get(at).cloned().unwrap_or_default(),
                Head {
                    router: docs.router.clone(),
                    chunks,
                    ids,
                    slots,
                    index: docs.index.clone(),
                    directory: docs.directory.clone(),
                    maps: Vec::new(),
                    valued: docs.valued.clone(),
                    values,
                },
            ));
        }
        Ok(heads)
    }

    /// docs/spec/fields/log.yaml, Born: the push that inserted the row held the field bare, its
    /// render written into the row and none of its documents kept, so the field stands unstarted
    /// on that value; the writers' indices and receipts stay, as the component's do.
    pub(super) fn bare(&mut self) -> Out<()> {
        self.value = self.render()?;
        self.started = false;
        self.first = None;
        self.addresses.clear();
        self.contents.clear();
        self.kinds.clear();
        self.docs.clear();
        self.maps.clear();
        self.next = 0;
        self.named.clear();
        Ok(())
    }

    /// The head's render: what the row takes at a settle.
    pub(super) fn render(&self) -> Out<Value> {
        let mut row = Containers::empty(self.kind.clone()).map_err(held)?;
        row.jump(self.full()?, None, true).map_err(held)?;
        row.read().map_err(held)
    }

    /// A plain mutation's write of the whole field, `write` drawn over the row: one of a field not
    /// started moves the row and starts nothing (docs/spec/fields/log.yaml, Hosted); one of a
    /// started field that moves the row overwrites the field, the fold after it laying the
    /// row's value as a first state past the control (docs/spec/fields/log.yaml, Reseeded).
    pub(super) fn plain(&mut self, write: &mut dyn FnMut(&Value) -> Value) -> Out<()> {
        let value = write(&self.value);
        if !self.started {
            self.value = value;
            self.version += 1;
            return Ok(());
        }
        if value == self.value {
            return Ok(());
        }
        self.version += 1;
        self.seeded = Some(self.version);
        self.first = Some(storage::held::digest(&value));
        self.raw = None;
        self.maps.clear();
        self.kept.clear();
        self.value = value;
        if matches!(self.kind, Kind::Text) {
            self.born()?;
            self.value = self.render()?;
            return Ok(());
        }
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        hasher.value(&self.value);
        let digest = value::Hex::encode(&hasher.finish());
        let nonce = (u64::from(self.version) + 1).to_string();
        let adopter = Writer::adopt(
            (u64::from(self.version), &nonce),
            digest.get(..32).unwrap_or(&digest),
        );
        let index = self
            .writers
            .keys()
            .copied()
            .filter(|index| *index >= ADOPTED)
            .max()
            .map_or(ADOPTED, |index| index + 1)
            .max(sequence::chunk::fold::reserve(&self.kind, &self.value));
        self.writers.insert(index, adopter);
        let laid = Containers::laid(
            self.kind.clone(),
            &self.value,
            (adopter.tie(), index),
            &mut self.next,
        )
        .map_err(held)?;
        self.addresses = laid
            .containers
            .values()
            .map(|held| held.address.clone())
            .collect();
        self.contents = laid.containers.values().map(|held| held.content).collect();
        self.kinds = laid
            .containers
            .values()
            .map(|held| held.kind.clone())
            .collect();
        self.docs = laid
            .containers
            .values()
            .map(|held| held.head.clone())
            .collect();
        self.value = self.render()?;
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Ahead: a member deletes `text` another places at the text's end,
    /// ahead of it, the delete folded first, with the insert in its fold or, `split`, the next.
    pub(super) fn ahead(&mut self, text: &str, split: bool) -> Out<()> {
        self.start()?;
        let Value::String(shown) = &self.value else {
            return Err("an ahead pair over a value that is no text".to_owned());
        };
        let next = Value::String(format!("{shown}{text}"));
        let (striker, inserter) = (AHEAD, AHEAD + 1);
        let writer = Writer::replica("twin ahead inserter");
        self.writers
            .insert(striker, Writer::replica("twin ahead striker"));
        self.writers.insert(inserter, writer);
        let mut offs = 1;
        let author = (Author::deployment(Who::Index(inserter)), writer.tie());
        let placed = self.correction(&next, author, &mut offs)?;
        let deleted: Vec<Edited> = placed
            .iter()
            .map(|edited| Edited {
                address: edited.address.clone(),
                ops: edited
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        Op::Insert { spans, .. } => Some(Op::Ahead(Box::new(Op::Delete {
                            spans: spans.clone(),
                        }))),
                        _ => None,
                    })
                    .collect(),
            })
            .collect();
        let counter = i64::from(self.version);
        let delete = (striker, counter, deleted, None);
        let place = (inserter, counter, placed, None);
        self.named.extend([striker, inserter]);
        self.version += 1;
        if split {
            self.fold(&[delete], false)?;
            self.version += 1;
            self.fold(&[place], false)?;
        } else {
            self.fold(&[delete, place], false)?;
        }
        Ok(())
    }

    /// A server mutation's write of the whole field, `write` drawn over the head's render: the
    /// component diffs the render to it under the outside writer's index and folds it, which ends
    /// a raw value, adopted from the containers as they stand.
    pub(super) fn outside(&mut self, write: &mut dyn FnMut(&Value) -> Value) -> Out<()> {
        self.start()?;
        self.raw = None;
        self.outside += 1;
        while self.writers.contains_key(&(OUTSIDE + self.outside)) {
            self.outside += 1;
        }
        let index = OUTSIDE + self.outside;
        let outside = Writer::replica(&format!("twin outside {index}"));
        self.writers.insert(index, outside);
        let mut writer = Containers::empty(self.kind.clone()).map_err(held)?;
        writer.write_as(outside).map_err(held)?;
        writer.ack(0, 0);
        writer.jump(self.full()?, Some(index), true).map_err(held)?;
        let read = writer.read().map_err(held)?;
        let next = write(&read);
        let sequence = writer.sequence;
        if writer
            .write(&next, sequence, 0, Mutation::default())
            .map_err(held)?
            .is_none()
        {
            return Ok(());
        }
        writer.mint(i64::MIN, usize::MAX);
        let records: Vec<Record> = writer
            .send(usize::MAX)
            .into_iter()
            .map(|(counter, edits)| (index, counter, edits, None))
            .collect();
        self.version += 1;
        self.fold(&records, true)
    }

    /// Every container as a render and a diff read it, in the order `Containers::stacked` lays
    /// them.
    fn correction(
        &self,
        written: &Value,
        author: (Author, Tie),
        counter: &mut i64,
    ) -> Out<Vec<Edited>> {
        type Laid<'a> = (
            Vec<&'a Chunk>,
            Vec<&'a Ids>,
            Vec<&'a Slots>,
            Vec<&'a Values>,
        );
        let laid: Vec<Laid<'_>> = self
            .docs
            .iter()
            .map(|docs| {
                (
                    docs.router
                        .entries()
                        .iter()
                        .filter_map(|entry| docs.chunks.get(&entry.inc))
                        .collect(),
                    docs.index
                        .shelves()
                        .iter()
                        .filter_map(|shelf| docs.ids.get(&shelf.number))
                        .collect(),
                    docs.directory
                        .shelves()
                        .iter()
                        .filter_map(|shelf| docs.slots.get(&shelf.number))
                        .collect(),
                    docs.valued
                        .shelves
                        .iter()
                        .filter_map(|shelf| docs.values.get(&shelf.number))
                        .collect(),
                )
            })
            .collect();
        let views: Vec<(Vec<String>, View<'_>)> = self
            .addresses
            .iter()
            .zip(&self.docs)
            .zip(&laid)
            .map(|((address, docs), (chunks, ids, slots, values))| {
                (
                    address.clone(),
                    View {
                        router: &docs.router,
                        maps: &docs.maps,
                        chunks,
                        ids,
                        slots,
                        values,
                    },
                )
            })
            .collect();
        folds::diff(&self.kind, &views, written, author, counter, false).map_err(|e| e.to_string())
    }

    /// A call of the writer at `index` (tie `tie`), keyed against `pairs`: each record its
    /// receipt of its `seed` answers, a receipt of another seed answering it `taken` and every
    /// later one of the call not run (docs/spec/sync/reclaim.yaml, Taken), one of its seed whose
    /// held rows were minted again answering it and every later one of the call not run
    /// (docs/spec/mutations/admission.yaml, Reminted); refused where
    /// `refused` names it (its handler threw), or logged as `handler` says its handler wrote
    /// ([`Ran`]), `more` drawing what one that writes more writes over its ops' render. A call
    /// keyed on a seed of a value the field's first state is not the seed of runs at head
    /// (`Head.moved`, docs/spec/fields/log.yaml, Outrun): its ops dropped,
    /// a handler that leaves the field or writes it as it read it retracted, one that writes more
    /// replaced by the correction from `S` to what it wrote, each to `unkeyed`; such a call that
    /// logs nothing starts nothing, as no row of it is logged. A call keyed against a control
    /// version a re-seed replaced, one of whose records no receipt answers, commits nothing
    /// (docs/spec/fields/log.yaml, Reseeded, Flipped).
    #[expect(
        clippy::too_many_lines,
        reason = "a call's receipts, its admission and its fold, each counted"
    )]
    pub(super) fn push(
        &mut self,
        (index, tie): (u32, Tie),
        (records, pairs): (&[Pushed], &[(String, Pair)]),
        (judge, handler, seed, push, ranked): Judges<'_>,
        more: &mut dyn FnMut(i64, &Value) -> Value,
    ) -> Out<Called> {
        self.taken = None;
        let seeded = self.seeded.map(|seeded| Version {
            counter: u64::from(seeded),
            nonce: u64::from(seeded) + 1,
        });
        let replaced = pairs.iter().any(|(_, pair)| pair.replaced(seeded));
        if replaced
            && records
                .iter()
                .any(|(_, counter, _)| !self.receipts.contains_key(&(tie, push(*counter))))
        {
            return Ok(Called::Rekeyed);
        }
        let first = if self.started {
            self.first
        } else {
            Some(storage::held::digest(&self.value))
        };
        let moved = pairs.iter().any(|(_, pair)| {
            pair.control.is_none() && pair.seed.is_some_and(|seed| Some(seed) != first)
        });
        let logs = records.iter().any(|(_, counter, _)| {
            !self.receipts.contains_key(&(tie, push(*counter))) && judge(*counter) != Judge::Refused
        });
        if !moved || logs {
            self.start()?;
        }
        let mut verdicts = Vec::with_capacity(records.len());
        let mut folding = Vec::new();
        let mut logged = false;
        let version = self.version + 1;
        for (_, counter, edits) in records {
            if self.taken.is_some()
                || verdicts
                    .iter()
                    .any(|verdict| matches!(verdict, Verdict::Reminted(_)))
            {
                verdicts.push(Verdict::NotRun);
                continue;
            }
            if let Some((verdict, held, rows)) = self.receipts.get(&(tie, push(*counter))) {
                if *held != seed(*counter) {
                    self.taken = Some(*counter);
                    verdicts.push(Verdict::NotRun);
                    continue;
                }
                self.receipted += 1;
                if rows != edits && *verdict == Verdict::Applied {
                    self.reminted += 1;
                    let mut sent = Vec::with_capacity(rows.len());
                    for edited in rows {
                        let row = sequence::chunk::op::Row {
                            ops: edited.ops.clone(),
                        }
                        .encode(sequence::chunk::op::Row::OWN, Some(tie))
                        .map_err(|error| error.to_string())?;
                        sent.push((edited.address.clone(), row));
                    }
                    verdicts.push(Verdict::Reminted(sent));
                } else {
                    verdicts.push(verdict.clone());
                }
                continue;
            }
            if judge(*counter) == Judge::Refused {
                verdicts.push(Verdict::Refused(Code::Rejected));
                continue;
            }
            logged = true;
            let rank = ranked(*counter);
            let pushed = push(*counter);
            let newest = self.newest.entry(index).or_default();
            *newest = (*newest).max(*counter);
            let written = self.written.entry(tie).or_default();
            *written = (*written).max(pushed);
            if moved {
                self.unkeyed.insert((index, *counter));
                self.moved += 1;
                let correction = match handler(*counter) {
                    Ran::As | Ran::Kept => Vec::new(),
                    Ran::More => {
                        let next = more(*counter, &self.value);
                        let mut offs = self.corrected.get(&index).copied().unwrap_or(1);
                        let author = (Author::deployment(Who::Index(index)), tie);
                        let correction = self.correction(&next, author, &mut offs)?;
                        self.corrected.insert(index, offs);
                        correction
                    }
                };
                if correction.is_empty() {
                    self.retracted += 1;
                    verdicts.push(Verdict::Retracted);
                } else {
                    self.version = version;
                    self.fold(&[(index, *counter, correction, rank)], false)?;
                    self.replaced += 1;
                    verdicts.push(Verdict::Replaced);
                }
                continue;
            }
            match handler(*counter) {
                Ran::As => {
                    folding.push((index, *counter, edits.clone(), rank));
                    verdicts.push(Verdict::Applied);
                }
                Ran::Kept => {
                    self.retracted += 1;
                    verdicts.push(Verdict::Retracted);
                }
                Ran::More => {
                    folding.push((index, *counter, edits.clone(), rank));
                    self.version = version;
                    self.fold(&folding, true)?;
                    folding.clear();
                    let next = more(*counter, &self.value);
                    let mut offs = self.corrected.get(&index).copied().unwrap_or(1);
                    let author = (Author::deployment(Who::Index(index)), tie);
                    let correction = self.correction(&next, author, &mut offs)?;
                    self.corrected.insert(index, offs);
                    if correction.is_empty() {
                        verdicts.push(Verdict::Applied);
                        continue;
                    }
                    self.fold(&[(index, *counter, correction, rank)], false)?;
                    self.replaced += 1;
                    verdicts.push(Verdict::Replaced);
                }
            }
        }
        if logged {
            self.version = version;
            if !folding.is_empty() {
                self.fold(&folding, true)?;
            }
            self.named.insert(index);
        }
        for ((_, counter, edits), verdict) in records.iter().zip(&verdicts) {
            if *verdict != Verdict::NotRun {
                self.receipts
                    .entry((tie, push(*counter)))
                    .or_insert_with(|| (verdict.clone(), seed(*counter), edits.clone()));
            }
        }
        Ok(Called::Ran(verdicts))
    }

    /// `records` folded at the current version, each admitted first where `admit` asks (a
    /// correction the deployment authored itself is not), by the fold a device follows them with
    /// ([`Docs::fold`]), and kept for a device at the version before (docs/spec/fields/log.yaml,
    /// Follow): one that numbers a document, or a second fold at one version, which the
    /// component's one fold of a version never is, breaks the chain instead
    /// (docs/spec/fields/merge.yaml, Floor).
    fn fold(&mut self, records: &[Record], admit: bool) -> Out<()> {
        let version = self.version;
        let next = self.next;
        self.hold_items(records)?;
        let mut applied = Applied::new();
        let mut floored = BTreeSet::new();
        let mut whole = true;
        let mut entries = Vec::new();
        for (at, address) in self.addresses.iter().enumerate() {
            let mut ops: Vec<Edit<'_>> = Vec::new();
            for (r, (writer, counter, edits, rank)) in records.iter().enumerate() {
                for (e, edited) in edits.iter().enumerate() {
                    if named(*writer, edited)? == *address {
                        ops.push(((r, e), *writer, *counter, edited, *rank));
                    }
                }
            }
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
            let mut refused = None;
            let writers = &self.writers;
            let folded = &mut self.folded;
            let written = docs.fold(
                (*content, kind),
                (&BOUND, &mut self.next, version),
                &mut |fold| {
                    fold.following();
                    for (at, writer, counter, edited, rank) in &ops {
                        if let Err(why) = admitted(
                            fold,
                            writers,
                            (*writer, *counter, &edited.ops, *rank),
                            admit,
                        ) {
                            refused = Some(why);
                            return Err(storage::StorageError::Invariant(String::new()));
                        }
                        if let Some(followed) = fold.applied() {
                            applied.insert(*at, followed.ops.clone());
                            whole &= followed.whole;
                            if followed.floored {
                                floored.insert(at.0);
                            }
                        }
                        *folded += 1;
                    }
                    Ok(())
                },
            );
            let Written { head, dropped } =
                written.map_err(|e| refused.take().unwrap_or_else(|| e.to_string()))?;
            for number in &dropped {
                docs.values.remove(number);
            }
            for values in head.values {
                docs.values.insert(values.number, values);
            }
            docs.valued = head.valued;
            for map in head.maps {
                docs.chunks.remove(&map.inc);
                docs.maps.insert(map.clone());
                self.maps.push(map);
            }
            for chunk in head.chunks {
                if address.is_empty() && matches!(self.kind, Kind::Text) {
                    entries.push((
                        chunk.inc,
                        u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX),
                    ));
                }
                docs.chunks.insert(chunk.inc, chunk);
            }
            for ids in head.ids {
                docs.ids.insert(ids.number, ids);
            }
            for slots in head.slots {
                docs.slots.insert(slots.number, slots);
            }
            docs.router = head.router;
            docs.index = head.index;
            docs.directory = head.directory;
        }
        whole &= self.shown(records)?;
        self.keeps(records, (applied, &floored, whole), entries, next)?;
        self.value = self.render()?;
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Follow: the fold at `version` as a follow carries it, each
    /// record's ops as the fold applied them, `applied` by record and edit, its rank where it
    /// `floored`, and the router entries it gave a held text's chunks.
    fn kept_fold(
        &self,
        records: &[Record],
        (mut applied, floored): (Applied, &BTreeSet<usize>),
        (entries, next, version): (Vec<(Inc, u32)>, Inc, u32),
    ) -> Out<Kept> {
        let records = records
            .iter()
            .enumerate()
            .map(|(r, (index, counter, edits, rank))| {
                Ok(Landed {
                    writer: *self
                        .writers
                        .get(index)
                        .ok_or_else(|| format!("index {index} names no writer"))?,
                    index: *index,
                    counter: *counter,
                    edits: edits
                        .iter()
                        .enumerate()
                        .map(|(e, edited)| Edited {
                            address: edited.address.clone(),
                            ops: applied
                                .remove(&(r, e))
                                .unwrap_or_else(|| edited.ops.clone()),
                        })
                        .collect(),
                    rank: rank.filter(|_| floored.contains(&r)),
                })
            })
            .collect::<Out<_>>()?;
        Ok(Kept {
            counter: version,
            nonce: u64::from(version) + 1,
            next,
            followed: Followed { records },
            entries,
        })
    }

    /// docs/spec/fields/merge.yaml, Floor: the fold just made at the current version, kept or not.
    fn keeps(
        &mut self,
        records: &[Record],
        (applied, floored, whole): (Applied, &BTreeSet<usize>, bool),
        entries: Vec<(Inc, u32)>,
        next: Inc,
    ) -> Out<()> {
        let version = self.version;
        let numbered = self.next != next;
        match self.kept.last_mut() {
            Some((at, folding)) if *at == version => *folding = Folded::Unkept,
            _ if numbered => {
                self.kept.clear();
                self.kept.push((version, Folded::Unkept));
            }
            _ if !whole => self.kept.push((version, Folded::Unkept)),
            _ => {
                let kept = self.kept_fold(records, (applied, floored), (entries, next, version))?;
                self.kept.push((version, Folded::Kept(kept)));
            }
        }
        Ok(())
    }

    fn shown(&self, records: &[Record]) -> Out<bool> {
        for (writer, _, edits, _) in records {
            for edited in edits {
                if !self.housed(&named(*writer, edited)?)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// docs/spec/fields/log.yaml, Follow: whether the item housing the container at `address`, if
    /// any, is shown: it stands, with every node above it.
    fn housed(&self, address: &[String]) -> Out<bool> {
        let Some(at) = address.iter().position(|key| key.starts_with('$')) else {
            return Ok(true);
        };
        let holder = address.get(..at).unwrap_or_default();
        let docs = self
            .addresses
            .iter()
            .position(|held| held == holder)
            .and_then(|at| self.docs.get(at))
            .ok_or("an item's container under no list or tree")?;
        let mut id = address
            .get(at)
            .and_then(|key| ItemId::decode(key.get(1..)?));
        while let Some(node) = id {
            let number = docs.index.find(&node).map_err(|e| e.to_string())?;
            let Some(placed) = docs.ids.get(&number).and_then(|ids| ids.get(&node)) else {
                return Ok(false);
            };
            id = placed.node.as_ref().and_then(|node| node.parent);
        }
        Ok(true)
    }

    /// docs/spec/fields/kinds.yaml, Composed: each item's container `records` write that the
    /// field holds no container at, made by its address alone as one empty chunk numbered from
    /// its own first incarnation.
    fn hold_items(&mut self, records: &[Record]) -> Out<()> {
        let mut field: Option<Containers> = None;
        for (writer, _, edits, _) in records {
            for edited in edits {
                let address = named(*writer, edited)?;
                if self.addresses.contains(&address) {
                    continue;
                }
                let field = match &mut field {
                    Some(field) => field,
                    None => field.insert(Containers::empty(self.kind.clone()).map_err(held)?),
                };
                let Some(content) = field.content_at(&address) else {
                    return Err("a container the field does not declare".to_owned());
                };
                let kind = if content == Content::Marks {
                    Kind::Rich
                } else {
                    Kind::Text
                };
                self.docs.push(Docs::item(content).map_err(held)?);
                self.addresses.push(address);
                self.contents.push(content);
                self.kinds.push(kind);
            }
        }
        Ok(())
    }
}

/// `edited`'s address, its items' `_id`s read under `writer`, the index its record names
/// (docs/spec/fields/kinds.yaml, Composed).
fn named(writer: u32, edited: &Edited) -> Out<Vec<String>> {
    folds::named(&edited.address, &[writer])
        .map(|named| named.unwrap_or_else(|| edited.address.clone()))
        .map_err(|e| e.to_string())
}

/// What a call's records are judged by, by counter: whether a handler threw or its fold refuses
/// it, what it wrote, the record's seed, the push that carries it.
pub(super) type Judges<'a> = (
    &'a dyn Fn(i64) -> Judge,
    &'a dyn Fn(i64) -> Ran,
    &'a dyn Fn(i64) -> u64,
    &'a dyn Fn(i64) -> i64,
    &'a dyn Fn(i64) -> Option<Rank>,
);

/// One record's ops folded at its rank (`component/chunked/fold.ts`, `#rank`), admitted first
/// unless the deployment authored them itself (a correction).
fn admitted(
    fold: &mut Fold<'_>,
    writers: &BTreeMap<u32, Writer>,
    (writer, counter, ops, rank): (u32, i64, &[sequence::chunk::op::Op], Option<Rank>),
    admit: bool,
) -> Out<()> {
    let refused =
        |why: &str| format!("EMBEDDED_INVARIANT: admission refused #{writer}.{counter}: {why}");
    if let Some(why) = untied(writers, ops, writer) {
        return Err(refused(&why));
    }
    if admit && let Some(why) = unadmitted(fold, ops, writer)? {
        return Err(refused(why));
    }
    fold.ranked(rank);
    fold.record(ops, &[writer])
        .map(drop)
        .map_err(|e| format!("EMBEDDED_INVARIANT: the fold refused #{writer}.{counter}: {e}"))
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
    writers: &BTreeMap<u32, Writer>,
    ops: &[sequence::chunk::op::Op],
    writer: u32,
) -> Option<String> {
    use sequence::chunk::key::Who;
    let own = writers.get(&writer).map(Writer::tie);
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
        match writers.get(&index).map(Writer::tie) {
            None => unnamed = true,
            Some(held) if held != spelled || (index != writer && Some(held) == own) => {
                return Some(format!(
                    "index {index} spells tie {spelled:016x}, held {held:016x}"
                ));
            }
            Some(_) => {}
        }
    }
    unnamed.then(|| "a place under an index the dictionary gives no writer".to_owned())
}
