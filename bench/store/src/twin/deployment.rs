//! The twin's deployment: the smallest stand-in that answers a device's frames. It stands in for
//! the chunked component's fold (`src/component/chunked/fold.ts`, `Folding.run`) run at once, in
//! commit order, at every push and every write from outside, and for the chunk query a device's
//! held field reads (`chunks.view`): the field's documents per container, folded under the
//! deployment's bound by the engine's Rust port (`sequence::chunk::fold`), each push's records
//! admitted as `Check` and `Head` admit them (a place or item another author minted, a tie the
//! dictionary does not give its index: `EMBEDDED_INVARIANT`) and receipted by writer and counter, so
//! a call sent again is answered from its receipts and folds nothing twice
//! (docs/spec/mutations/admission.yaml, Resend).
//!
//! It stands in for none of the deployment's own reads: no stale snapshot, no settle window, no
//! replayed handler or correction, no plain write left for an adoption. The TypeScript oracle
//! (`packages/embedded/bench/oracle`) drives those over the real component.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use remote::held::{Chunks, Code, Page, Shape, Verdict, Version};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Chunks as _, Content, Edited, Fold};
use sequence::chunk::items::Ids;
use sequence::chunk::key::{Inc, Tie};
use sequence::chunk::keyed::Slots;
use sequence::chunk::map::Map;
use sequence::chunk::values::Values;
use sequence::{Kind, Writer};
use storage::held::{Containers, Docs, Head, Mutation};
use value::{Value, Writer as Bytes};

use super::Out;

/// The deployment's bound on a chunk: small, so a 400-item seed re-keys within a history.
const BOUND: Bound = Bound {
    bytes: 4096,
    chars: usize::MAX,
    runs: Bound::RUNS,
};

/// The dictionary index of the first write from outside the replicated functions: each is its
/// own writer, as each server mutation's run is.
const OUTSIDE: u32 = 100;

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
pub(super) fn held(error: storage::StorageError) -> String {
    error.to_string()
}

/// A record as a call carries it: its writer's index, its counter, its rows.
pub(super) type Record = (u32, i64, Vec<Edited>);

pub(super) struct Deployment {
    kind: Kind,
    name: String,
    /// The row's value: the seed until the field starts, the head's render after.
    pub value: Value,
    started: bool,
    addresses: Vec<Vec<String>>,
    contents: Vec<Content>,
    kinds: Vec<Kind>,
    docs: Vec<Docs>,
    next: Inc,
    /// Commits: one a push or an outside write.
    pub version: u32,
    maps: Vec<Map>,
    ties: BTreeMap<u32, Tie>,
    /// The writers a fold gave their index, which a chunk answer names.
    named: BTreeSet<u32>,
    receipts: BTreeMap<(u32, i64), Verdict>,
    /// Writes from outside so far.
    outside: u32,
    /// Records folded, and folds a receipt answered instead.
    pub folded: u64,
    pub receipted: u64,
}

impl Deployment {
    pub(super) fn new(kind: Kind, name: &str, value: Value) -> Self {
        Self {
            kind,
            name: name.to_owned(),
            value,
            started: false,
            addresses: Vec::new(),
            contents: Vec::new(),
            kinds: Vec::new(),
            docs: Vec::new(),
            next: 0,
            version: 0,
            maps: Vec::new(),
            ties: BTreeMap::new(),
            named: BTreeSet::new(),
            receipts: BTreeMap::new(),
            outside: 0,
            folded: 0,
            receipted: 0,
        }
    }

    /// The field's first state, the seed of the row's value (docs/spec/fields/merge.yaml, Born),
    /// its adoption at index 0.
    pub(super) fn start(&mut self) -> Out<()> {
        if self.started {
            return Ok(());
        }
        let born = Containers::seed(self.kind.clone(), &self.value, &self.name).map_err(held)?;
        self.next = born
            .head
            .iter()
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
        self.addresses.clone_from(&born.addresses);
        self.contents.clone_from(&born.contents);
        self.kinds.clone_from(&born.kinds);
        self.docs.clone_from(&born.head);
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        hasher.value(&self.value);
        let digest = value::Hex::encode(&hasher.finish());
        let adopted = Writer::adopt(&self.name, (0, ""), digest.get(..32).unwrap_or(&digest));
        self.ties.insert(0, adopted.tie());
        self.started = true;
        self.version += 1;
        self.value = self.render()?;
        Ok(())
    }

    /// The dictionary gives `index` to the writer of tie `tie`.
    pub(super) fn name(&mut self, index: u32, tie: Tie) {
        self.ties.insert(index, tie);
    }

    /// The page a device reads of the row: its version entry and digest.
    pub(super) fn page(&self) -> Page {
        if !self.started {
            return Page {
                row: None,
                digest: 0,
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

    /// The chunk answer the field's read gives the writer at `index`, as `writer`.
    pub(super) fn chunks(&self, writer: Writer, index: u32) -> Out<Chunks> {
        if !self.started {
            return Ok(Chunks::Unstarted { page: self.page() });
        }
        let mut containers = Vec::with_capacity(self.docs.len());
        let mut encoded = Vec::new();
        for (at, docs) in self.docs.iter().enumerate() {
            let mut shelves = Bytes::new();
            match self.contents.get(at) {
                Some(Content::Keyed) => docs.directory.write(&mut shelves),
                _ => docs.index.write(&mut shelves),
            }
            .map_err(|e| e.to_string())?;
            containers.push(Shape {
                address: self.addresses.get(at).cloned().unwrap_or_default(),
                router: docs.router.clone(),
                shelves: Some(shelves.finish()),
            });
            for chunk in docs.chunks.values() {
                encoded.push((chunk.inc, chunk.encode().map_err(|e| e.to_string())?));
            }
            for ids in docs.ids.values() {
                encoded.push((ids.number, ids.encode().map_err(|e| e.to_string())?));
            }
            for slots in docs.slots.values() {
                encoded.push((slots.number, slots.encode()));
            }
        }
        Ok(Chunks::Started {
            control: Version {
                counter: u64::from(self.version),
                nonce: u64::from(self.version) + 1,
            },
            page: self.page(),
            writer,
            own: self.named.contains(&index).then_some(index),
            members: Vec::new(),
            status: None,
            containers,
            docs: encoded,
            maps: self.maps.clone(),
            raw: None,
        })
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

    /// The head's render: what the row takes at a settle.
    pub(super) fn render(&self) -> Out<Value> {
        let mut row = Containers::empty(self.kind.clone()).map_err(held)?;
        row.jump(self.full()?, None).map_err(held)?;
        row.read().map_err(held)
    }

    /// A server mutation's write of the whole field, `write` drawn over the head's render: the
    /// component diffs the render to it under the outside writer's index and folds it.
    pub(super) fn outside(&mut self, write: &mut dyn FnMut(&Value) -> Value) -> Out<()> {
        self.start()?;
        self.outside += 1;
        let index = OUTSIDE + self.outside;
        let tie = Writer::replica(&format!("twin outside {index}")).tie();
        self.ties.insert(index, tie);
        let mut writer = Containers::empty(self.kind.clone()).map_err(held)?;
        writer.retie(tie);
        writer.ack(0, 0);
        writer.jump(self.full()?, Some(index)).map_err(held)?;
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
        writer.mint(usize::MAX);
        let records: Vec<Record> = writer
            .send(usize::MAX)
            .into_iter()
            .map(|(counter, edits)| (index, counter, edits))
            .collect();
        self.fold(&records)
    }

    /// A call of the writer at `index`: each record its receipt answers, refused where `refused`
    /// names it (its handler threw), or folded.
    pub(super) fn push(
        &mut self,
        index: u32,
        records: &[(String, i64, Vec<Edited>)],
        refused: &BTreeSet<i64>,
    ) -> Out<Vec<Verdict>> {
        self.start()?;
        let mut verdicts = Vec::with_capacity(records.len());
        let mut folding = Vec::new();
        for (_, counter, edits) in records {
            if let Some(verdict) = self.receipts.get(&(index, *counter)) {
                self.receipted += 1;
                verdicts.push(verdict.clone());
            } else if refused.contains(counter) {
                verdicts.push(Verdict::Refused(Code::Rejected));
            } else {
                folding.push((index, *counter, edits.clone()));
                verdicts.push(Verdict::Applied);
            }
        }
        if !folding.is_empty() {
            self.fold(&folding)?;
            self.named.insert(index);
        }
        for ((_, counter, _), verdict) in records.iter().zip(&verdicts) {
            self.receipts.insert((index, *counter), verdict.clone());
        }
        Ok(verdicts)
    }

    fn fold(&mut self, records: &[Record]) -> Out<()> {
        self.version += 1;
        let version = self.version;
        for (at, address) in self.addresses.iter().enumerate() {
            let ops: Vec<(u32, i64, &Edited)> = records
                .iter()
                .flat_map(|(writer, counter, edits)| {
                    edits.iter().map(move |edited| (*writer, *counter, edited))
                })
                .filter(|(_, _, edited)| edited.address == *address)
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
                Content::List | Content::Tree => fold.indexed(index),
                Content::Keyed => fold.keyed(directory, kind),
                Content::Marks => fold.valued(docs.valued.clone()),
                Content::Text => fold,
            };
            for (writer, counter, edited) in ops {
                if let Some(why) = untied(&self.ties, &edited.ops, writer) {
                    return Err(format!(
                        "EMBEDDED_INVARIANT: admission refused #{writer}.{counter}: {why}"
                    ));
                }
                if let Some(why) = unadmitted(&mut fold, &edited.ops, writer)? {
                    return Err(format!(
                        "EMBEDDED_INVARIANT: admission refused #{writer}.{counter}: {why}"
                    ));
                }
                fold.ranked(None);
                fold.record(&edited.ops, &[writer]).map_err(|e| {
                    format!("EMBEDDED_INVARIANT: the fold refused #{writer}.{counter}: {e}")
                })?;
                self.folded += 1;
            }
            let mut folded = fold
                .finish(&BOUND, &mut self.next, version)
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
                    &BOUND,
                    &mut self.next,
                    version,
                )
                .map_err(|e| e.to_string())?;
            for number in &applied.dropped {
                docs.values.remove(number);
            }
            for values in entered.into_values().chain(applied.written.iter().cloned()) {
                docs.values.insert(values.number, values);
            }
            docs.valued = folded.valued;
            for map in folded.maps {
                docs.chunks.remove(&map.inc);
                docs.maps.insert(map.clone());
                self.maps.push(map);
            }
            for chunk in folded.chunks {
                docs.chunks.insert(chunk.inc, chunk);
            }
            for ids in folded.ids {
                docs.ids.insert(ids.number, ids);
            }
            for slots in folded.slots {
                docs.slots.insert(slots.number, slots);
            }
            docs.router = folded.router;
            docs.index = folded.index;
            docs.directory = folded.directory;
        }
        self.value = self.render()?;
        Ok(())
    }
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
