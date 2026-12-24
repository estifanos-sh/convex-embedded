//! The engine's cost laws on the chunk core the product runs for plain
//! kinds: the device's held field (`storage::held::{Chars, Containers}`) and the deployment's fold
//! of its records, each counted at `n` and `10n` and printed as the `gate` lines `run.ts --race
//! scale` reads. A row is flat when its count at `10n` is at most twice its count at `n`.
//!
//! - `assigns` (Q7), `members` (Q8), `plain appends` (Q17): the write law's diff of a one-field
//!   write against a map of `n` plain fields, one more member against a set of `n` and one value
//!   appended to a list of `n` plain values, in allocations.
//! - `tree place` (Q15): a node added to a tree of `n` plain nodes, the write's fold apart from
//!   its diff (the whole-value write floor), in allocations and bytes.
//! - `settle` (Q9): a record moving `k` items of a list of plain values, each dropped since by
//!   another writer, folded by the deployment after that writer's: linear in `k`.
//! - `list append` (G19): a value appended to a list of 100 and of 8,192 plain values, folded and
//!   flushed: the documents written flat, and their bytes at most that many of the largest.
//! - `tree move` (G20): a node with a 1,000-node and with a 10,000-node subtree moved under
//!   another root: the fold's allocations and the documents its flush writes, within 2x, and their
//!   bytes at most that many of the largest. Both subtrees span chunks cut under the bound; a
//!   1-node one shares a single chunk with its tree, so its move writes a chunk a few bytes long
//!   where a larger one writes chunks the bound caps.
//! - `local fold` (Unreplicated): 1,000 and 10,000 values inserted at one place of a list of 100,
//!   each write folded into the head as a device that does not replicate folds its own job's
//!   (docs/spec/mutations/scheduler.yaml, Unreplicated) and flushed: the bytes the last 20 folds
//!   allocated and their flushes wrote, a write. The head's chunk takes every insert, for a local
//!   fold mints no incarnation, so it is red.
//! - `page steps` (Unreplicated): 10,000 and 100,000 values written in one write at one place of
//!   a list of 100 and folded into the head's one chunk, then 20 more inserted in their middle: the
//!   pages and page nodes a write and its fold look at (`pages::steps`), within 2x of the
//!   logarithm of the documents the chunk is written as times its count at the smaller size, so
//!   a write to an unbounded chunk costs a descent of its pages, never a scan of them.
//! - `pending inserts` (Born): 1,000 and 10,000 values inserted at one place of a list of 100,
//!   each write left pending, so they pile up in one chunk of the view: the bytes the last 20
//!   writes allocated past their diffs, a write.
//! - `churn` (G21): texts typed to 10k and 100k chars at random places, then deleted back to 1k,
//!   each record folded as the device folds its own: the chunks, router entries, pieces and a
//!   keystroke's steps within 2x of a text typed to 1k afresh; and the keys of the surviving
//!   pieces as the flushed chunks spell them: their levels within `c` times the log2 of the text's
//!   peak size (`c` set from the text typed to 1k afresh, the average at once and the deepest at
//!   twice, for a deepest of 1,000 keys is a tail the average does not bound), the places a key
//!   spells after those it shares with the key before it at most its levels, and the bytes a
//!   spelled place within 2x of a text typed to 1k afresh. The chunk bytes of a surviving piece
//!   are reported, not gated.
//! - `keystroke` and `seeded keystroke` (20): a keystroke into a text `n` long that the device
//!   installed from the deployment's bounded chunks, and into one it holds as its seed: its
//!   allocations, bytes allocated and elements weighed, each at most 1.6x its floor (the
//!   spike's E1; the seeded text's bytes 135 B, what a keystroke into a keyed piece leaves resident).
//!   `keystroke fold`: the deployment's fold of one keystroke into its bounded chunks, the
//!   elements it weighs at most 1.6x the floor of 4, and its page steps. `typed at the end`:
//!   keystrokes at the end of the device's own text, one local piece `n` chars long, each read
//!   back as its store keeps it (`Chars::kept`): the chars walked to find a byte offset in a
//!   piece's text, flat from `n` to `10n`. `chunk laws keystroke` runs these rows alone.
//! - `scatter` (S1) and `paged` (S3): `n` remote inserts scattered over a 100,000- and a
//!   3,000,000-char text, folded in one call and landing on the device as one jump: per insert,
//!   the view's steps and the allocations.
//! - `seed cut` (Born): a text of 1 MB and of 10 MB seeded, its one chunk cut under the bound
//!   (docs/spec/fields/merge.yaml, Born): the router entries the cut seated and its allocations,
//!   a chunk.
//! - `composed inserts` (Composed): `n` maps each holding a text written in one write into an
//!   empty composed list: the new items its diff looks at to name each written one, and its
//!   allocations, an item, flat, as the diff names them through one lookup built once.
//! - `hidden pieces` (Hidden): a text written whole `n` times, never answered, so each write's
//!   struck chars stay hidden pieces: the tree steps a render and a base take, flat in `n`.
//! - `tree read back` (Undone): `n` branches of three nodes, one write dropping the top of every
//!   other branch and the middle of the rest, their other nodes kept: the nodes a version from
//!   before the write reads under another parent or in another place than they stood, none.
//! - `list read back` (Undone): the same of `n` items, one write dropping every other one and
//!   reversing the rest.
//! - `chain hung` (Cycle): one record hanging each node of a chain of `n` where it stands, as a
//!   landing over the chain is taken back: the nodes its fold climbs, a hang.
//! - `leaves` (Q10): a value of `n` and `10n` bytes written by a set add, a map assign, a list
//!   insert and a tree node's placement: the bytes allocated and the peak grow by at most the
//!   original copies of the encoding's growth, and the allocations stay equal.

use std::rc::Rc;

use sequence::Kind;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Chunks, Content, Fold};
use sequence::chunk::key::{Author, El, Inc, Key, Minter, Part, Run, Who, levels};
use sequence::chunk::map::Maps;
use sequence::chunk::mint::mint;
use sequence::chunk::op::Op;
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text};
use storage::held::{Chars, Containers, Doc, Flush, Mutation};
use value::{Object, Value};

use super::replica::Deployment;
use super::world::{Out, Random, TIE, fault, writer};
use crate::HEAP;
use crate::scale::gate;

const BOUND: Bound = Bound {
    bytes: 4096,
    chars: usize::MAX,
    runs: Bound::RUNS,
};

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
fn held(error: storage::StorageError) -> String {
    error.to_string()
}

fn int(at: usize) -> Value {
    Value::Int64(i64::try_from(at).unwrap_or(i64::MAX))
}

fn wide(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// A field of `kind` seeded with `value`, its view folded and its seed's documents flushed, so a
/// count after it is the write's alone.
fn seeded(kind: Kind, value: &Value) -> Out<Containers> {
    let mut field = Containers::seed(kind, value).map_err(held)?;
    field.freshen().map_err(held)?;
    field.read().map_err(held)?;
    field.flush().map_err(held)?;
    Ok(field)
}

/// The documents a flush writes and their bytes, the largest apart; its records aside.
fn written(flush: &Flush) -> (u64, u64, u64) {
    let sizes: Vec<u64> = flush
        .docs
        .iter()
        .map(|(_, _, _, bytes)| wide(bytes.as_ref().map_or_default(Vec::len)))
        .collect();
    (
        wide(sizes.len()),
        sizes.iter().sum(),
        sizes.iter().copied().max().unwrap_or(0),
    )
}

/// Every unit of a flat gate, `<= 2x`.
fn flat(item: &str, name: &str, (n, m): (u64, u64), units: &[(&str, u64, u64)]) -> Vec<String> {
    units
        .iter()
        .filter(|(_, at, at_m)| *at > 0 || *at_m > 0)
        .map(|(unit, at, at_m)| {
            gate(
                item,
                name,
                unit,
                (n, m),
                (*at, *at_m),
                "<= 2x",
                *at_m <= 2 * (*at).max(1),
            )
        })
        .collect()
}

/// The allocations the diff of `written` makes against a field of `kind` holding `value`.
fn diffed(kind: Kind, value: &Value, written: &Value) -> Out<u64> {
    let mut field = seeded(kind, value)?;
    let version = field.sequence;
    let (usage, edits) = HEAP.measure(|| field.diffed(written, version, 0));
    if edits
        .map_err(held)?
        .iter()
        .all(|edited| edited.ops.is_empty())
    {
        return Err("the write authors nothing".to_owned());
    }
    Ok(usage.blocks)
}

fn assigns(n: usize) -> Out<u64> {
    let name = |at: usize| format!("k{at:08}");
    let mut fields = Object::with_capacity(n);
    for at in 0..n {
        fields.insert(name(at).as_str(), Value::String(format!("value {at}")));
    }
    let held = Value::Object(fields.clone());
    fields.insert(name(n / 2).as_str(), Value::String("anew".to_owned()));
    diffed(Kind::Map(Vec::new()), &held, &Value::Object(fields))
}

fn members(n: usize) -> Out<u64> {
    let member = |at: usize| Value::String(format!("member {at:08}"));
    let held: Vec<Value> = (0..n).map(member).collect();
    let mut written = held.clone();
    written.push(Value::String("member another".to_owned()));
    diffed(Kind::Set, &Value::Array(held), &Value::Array(written))
}

fn appends(n: usize) -> Out<u64> {
    let held: Vec<Value> = (0..n).map(int).collect();
    let written = Value::Array(held.iter().cloned().chain([int(n)]).collect());
    diffed(
        Kind::List(Box::new(Kind::Value)),
        &Value::Array(held),
        &written,
    )
}

fn tree() -> Kind {
    Kind::Tree(Box::new(Kind::Map(Vec::new())))
}

fn node(v: usize, children: Vec<Value>) -> Value {
    let mut node = Object::with_capacity(2);
    node.insert("children", Value::Array(children));
    node.insert("v", int(v));
    Value::Object(node)
}

/// A tree's view as the laws edit it, each node holding its children.
fn roots(value: &Value) -> Out<Vec<Value>> {
    match crate::nested::nested(value) {
        Value::Array(roots) => Ok(roots),
        _ => Err("a tree that reads as no array".to_owned()),
    }
}

/// What writing `written` to `field` costs past its diff: the fold's allocations and bytes, and
/// the documents and bytes its record's own fold then flushes.
struct Placed {
    blocks: u64,
    bytes: u64,
    docs: u64,
    written: u64,
    largest: u64,
}

fn placed(field: &mut Containers, written: &Value) -> Out<Placed> {
    let version = field.sequence;
    let (diff, edits) = HEAP.measure(|| field.diffed(written, version, 0));
    edits.map_err(held)?;
    let (usage, wrote) = HEAP.measure(|| field.write(written, version, 0, Mutation::default()));
    let counter = wrote.map_err(held)?.ok_or("the write authors nothing")?;
    field.fold(counter).map_err(held)?;
    let (docs, bytes, largest) = written_by(field)?;
    Ok(Placed {
        blocks: usage.blocks.saturating_sub(diff.blocks),
        bytes: usage.allocated.saturating_sub(diff.allocated),
        docs,
        written: bytes,
        largest,
    })
}

fn written_by(field: &mut Containers) -> Out<(u64, u64, u64)> {
    Ok(written(&field.flush().map_err(held)?))
}

fn places(n: usize) -> Out<Placed> {
    let mut field = seeded(
        tree(),
        &crate::nested::flat(&Value::Array(
            (0..n).map(|at| node(at, Vec::new())).collect(),
        )),
    )?;
    let mut roots = roots(&field.read().map_err(held)?)?;
    roots.insert(n / 2, node(n, Vec::new()));
    placed(&mut field, &crate::nested::flat(&Value::Array(roots)))
}

/// A value appended to a list of `n` plain values: the documents its fold flushes, their bytes
/// and the largest.
fn appended(n: usize) -> Out<(u64, u64, u64)> {
    let held: Vec<Value> = (0..n).map(int).collect();
    let mut field = seeded(
        Kind::List(Box::new(Kind::Value)),
        &Value::Array(held.clone()),
    )?;
    let written = Value::Array(held.into_iter().chain([int(n)]).collect());
    let placed = placed(&mut field, &written)?;
    Ok((placed.docs, placed.written, placed.largest))
}

/// Two roots, the first holding `subtree` children: the first moved under the second.
fn moved(subtree: usize) -> Out<Placed> {
    let children = (0..subtree).map(|at| node(at + 2, Vec::new())).collect();
    let value = Value::Array(vec![node(0, children), node(1, Vec::new())]);
    let mut field = seeded(tree(), &crate::nested::flat(&value))?;
    let mut roots = roots(&field.read().map_err(held)?)?;
    let first = roots.remove(0);
    let Some(Value::Object(second)) = roots.first_mut() else {
        return Err("a second root".to_owned());
    };
    second.insert("children", Value::Array(vec![first]));
    placed(&mut field, &crate::nested::flat(&Value::Array(roots)))
}

/// A list of 100 plain values, then `n` values inserted one write each after the last one
/// inserted, every write left pending: the mean allocations and bytes of the last 20 writes past
/// their diffs.
fn pending(n: usize) -> Out<(u64, u64)> {
    let mut values: Vec<Value> = (0..100).map(int).collect();
    let mut field = seeded(
        Kind::List(Box::new(Kind::Value)),
        &Value::Array(values.clone()),
    )?;
    let (mut blocks, mut bytes) = (0, 0);
    for at in 0..n {
        values.insert(50 + at, int(100 + at));
        let written = Value::Array(values.clone());
        let version = field.sequence;
        if at + 20 < n {
            field
                .write(&written, version, 0, Mutation::default())
                .map_err(held)?
                .ok_or("the write authors nothing")?;
            continue;
        }
        let (diff, edits) = HEAP.measure(|| field.diffed(&written, version, 0));
        edits.map_err(held)?;
        let (usage, wrote) =
            HEAP.measure(|| field.write(&written, version, 0, Mutation::default()));
        wrote.map_err(held)?.ok_or("the write authors nothing")?;
        blocks += usage.blocks.saturating_sub(diff.blocks);
        bytes += usage.allocated.saturating_sub(diff.allocated);
    }
    Ok((blocks.div_ceil(20), bytes.div_ceil(20)))
}

/// A list of 100 plain values, then `n` values inserted one write each after the last one
/// inserted, each folded into the head and flushed: the mean bytes the last 20 folds allocated
/// and their flushes wrote.
fn local(n: usize) -> Out<(u64, u64)> {
    let mut values: Vec<Value> = (0..100).map(int).collect();
    let mut field = seeded(
        Kind::List(Box::new(Kind::Value)),
        &Value::Array(values.clone()),
    )?;
    let (mut bytes, mut written) = (0, 0);
    for at in 0..n {
        values.insert(50 + at, int(100 + at));
        let version = field.sequence;
        let counter = field
            .write(
                &Value::Array(values.clone()),
                version,
                0,
                Mutation::default(),
            )
            .map_err(held)?
            .ok_or("the write authors nothing")?;
        let (usage, folded) = HEAP.measure(|| field.fold(counter));
        folded.map_err(held)?;
        let (_, wrote, _) = written_by(&mut field)?;
        if at + 20 >= n {
            bytes += usage.allocated;
            written += wrote;
        }
    }
    Ok((bytes.div_ceil(20), written.div_ceil(20)))
}

/// `n` values written at one place of a list of 100 in one write and folded into the head's one
/// chunk, then 20 more inserted in their middle, each folded: the page steps a write and its fold
/// take, and the documents the first flush wrote.
fn paged(n: usize) -> Out<(u64, u64)> {
    let mut values: Vec<Value> = (0..100).map(int).collect();
    let mut field = seeded(
        Kind::List(Box::new(Kind::Value)),
        &Value::Array(values.clone()),
    )?;
    values.splice(50..50, (0..n).map(|at| int(100 + at)));
    let fold = |field: &mut Containers, values: &[Value]| -> Out<()> {
        let version = field.sequence;
        let counter = field
            .write(
                &Value::Array(values.to_vec()),
                version,
                0,
                Mutation::default(),
            )
            .map_err(held)?
            .ok_or("the write authors nothing")?;
        field.fold(counter).map_err(held)?;
        Ok(())
    };
    fold(&mut field, &values)?;
    let (docs, _, _) = written_by(&mut field)?;
    let steps = sequence::chunk::pages::steps();
    for at in 0..20 {
        values.insert(50 + n / 2, int(100 + n + at));
        fold(&mut field, &values)?;
    }
    Ok(((sequence::chunk::pages::steps() - steps).div_ceil(20), docs))
}

/// A text the device folds its own keystrokes into: typed to `peak` chars at random places, then
/// deleted at random places back to `kept`.
fn churned(peak: usize, kept: usize) -> Out<Chars> {
    let mut random = Random::new(29);
    let mut field = Chars::seed("").map_err(held)?;
    let shown = |field: &Chars| usize::try_from(field.view.total().shown).unwrap_or(0);
    while shown(&field) < peak {
        let at = wide(random.below(shown(&field) + 1));
        let counter = field.insert(at, "x").map_err(held)?;
        field.fold(counter).map_err(held)?;
    }
    while shown(&field) > kept {
        let at = wide(random.below(shown(&field)));
        let counter = field.delete(at, 1).map_err(held)?;
        field.fold(counter).map_err(held)?;
    }
    Ok(field)
}

/// The keys of a churned text's surviving pieces as its flushed chunks spell them: each piece's
/// levels, and the places a key spells after the ones it shares with the key before it.
#[derive(Default)]
struct Keys {
    pieces: u64,
    levels: u64,
    deepest: u64,
    spelled: u64,
    overspelled: u64,
    bytes: u64,
}

impl Keys {
    fn decode(flush: &Flush) -> Out<Self> {
        let mut keys = Self::default();
        for (_, doc, inc, bytes) in &flush.docs {
            let Some(bytes) = bytes else { continue };
            if !matches!(doc, Doc::Chunk) {
                continue;
            }
            let chunk = Chunk::stored(bytes, *inc).map_err(|refusal| refusal.to_string())?;
            let mut before: &[El] = &[];
            for seg in &chunk.text.segs {
                keys.piece(&seg.run, before);
                before = seg.run.get(1..).unwrap_or_default();
            }
        }
        Ok(keys)
    }

    fn piece(&mut self, run: &[El], before: &[El]) {
        let tail = run.get(1..).unwrap_or_default();
        let shared = tail.iter().zip(before).take_while(|(a, b)| a == b).count();
        let levels = wide(levels(run));
        let mut places = 0;
        for each in tail.iter().skip(shared) {
            self.bytes += spelling(each);
            places += u64::from(matches!(each.part(), Part::At(..) | Part::Escape(_)));
        }
        self.pieces += 1;
        self.levels += levels;
        self.deepest = self.deepest.max(levels);
        self.spelled += places;
        self.overspelled += u64::from(places > levels);
    }

    fn ratio(count: u64, of: u64) -> f64 {
        real(count) / real(of.max(1))
    }

    fn levels(&self) -> f64 {
        Self::ratio(self.levels, self.pieces)
    }

    fn places(&self) -> f64 {
        Self::ratio(self.spelled, self.pieces)
    }

    fn place(&self) -> f64 {
        Self::ratio(self.bytes, self.spelled)
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "counts of a bench text, far below 2^52"
)]
const fn real(count: u64) -> f64 {
    count as f64
}

/// The bytes an element of a run costs where a segment spells it (`codec::element`).
fn spelling(element: &El) -> u64 {
    let mut out = value::Writer::measure();
    // A writer's tie is spelled once a section, not once a place, so a place costs without it.
    match element.part() {
        Part::Inc(inc) => out.u32(inc),
        Part::Off(off) => out.i64(off),
        Part::Escape(inc) => {
            out.u32(0);
            out.u32(inc);
        }
        Part::At(position, author, _) => {
            out.u32(position.saturating_add(1));
            let writer = match author.who() {
                Who::Named(place) => place,
                Who::Index(index) => index.saturating_add(1),
            };
            out.u32(writer << 1 | u32::from(author.minter() == Minter::Deployment));
        }
    }
    wide(out.size())
}

/// What a churned text holds: its chunks, router entries, pieces and chunk bytes, and the steps
/// of 100 keystrokes at random places after; and its pieces' keys.
fn holds(mut field: Chars) -> Out<([u64; 5], Keys)> {
    let flush = field.flush().map_err(held)?;
    let keys = Keys::decode(&flush)?;
    let (docs, bytes, _) = written(&flush);
    let entries = wide(field.view.router.entries().len());
    let pieces = wide(field.view.tree.units());
    let mut random = Random::new(31);
    let steps = field.view.tree.steps();
    for _ in 0..100 {
        let n = usize::try_from(field.view.total().shown).unwrap_or(0);
        field.insert(wide(random.below(n + 1)), "y").map_err(held)?;
    }
    Ok((
        [
            docs,
            entries,
            pieces,
            bytes,
            field.view.tree.steps() - steps,
        ],
        keys,
    ))
}

/// The chunk bytes a surviving piece holds, of a churned text's `holds`.
#[expect(
    clippy::cast_precision_loss,
    reason = "byte and piece counts of a bench text, far below 2^52"
)]
fn per_piece(held: &[u64; 5]) -> f64 {
    held[3] as f64 / held[2].max(1) as f64
}

fn churn() -> Out<Vec<String>> {
    let (fresh, fresh_keys) = holds(churned(1_000, 1_000)?)?;
    let (small, small_keys) = holds(churned(10_000, 1_000)?)?;
    let (large, large_keys) = holds(churned(100_000, 1_000)?)?;
    let units = [
        "chunks",
        "router entries",
        "pieces",
        "steps of 100 keystrokes",
    ];
    let mut out: Vec<String> = [0, 1, 2, 4]
        .into_iter()
        .zip(units)
        .map(|(at, unit)| {
            let (fresh, small, large) = (fresh[at], small[at], large[at]);
            gate(
                "G21",
                "churn",
                unit,
                (10_000, 100_000),
                (small, large),
                &format!("<= 2x a text typed to 1k afresh ({fresh})"),
                small <= 2 * fresh.max(1) && large <= 2 * fresh.max(1),
            )
        })
        .collect();
    let sizes = (10_000, 100_000);
    let log = |peak: f64| peak.log2() / 1_000_f64.log2();
    let (grown, grown_m) = (log(10_000.0), log(100_000.0));
    let average = fresh_keys.levels();
    let (at, at_m) = (small_keys.levels(), large_keys.levels());
    out.push(gate(
        "G21",
        "churn",
        "key levels a surviving piece",
        sizes,
        (format!("{at:.2}"), format!("{at_m:.2}")),
        &format!(
            "<= {average:.2} x log2(peak) / log2(1k) = {:.2} and {:.2} (1k afresh: {average:.2} levels)",
            average * grown,
            average * grown_m,
        ),
        at <= average * grown && at_m <= average * grown_m,
    ));
    let (at, at_m) = (small_keys.deepest, large_keys.deepest);
    let deepest_bound = |grown: f64| 2.0 * average * grown;
    out.push(gate(
        "G21",
        "churn",
        "deepest key levels",
        sizes,
        (at, at_m),
        &format!(
            "<= 2 x {average:.2} x log2(peak) / log2(1k) = {:.2} and {:.2} (1k afresh: {} levels deepest)",
            deepest_bound(grown),
            deepest_bound(grown_m),
            fresh_keys.deepest,
        ),
        real(at) <= deepest_bound(grown) && real(at_m) <= deepest_bound(grown_m),
    ));
    let (at, at_m) = (small_keys.places(), large_keys.places());
    out.push(gate(
        "G21",
        "churn",
        "places spelled a key",
        sizes,
        (format!("{at:.2}"), format!("{at_m:.2}")),
        &format!(
            "<= its levels in every key (1k afresh: {:.2} places, {} keys over)",
            fresh_keys.places(),
            fresh_keys.overspelled + small_keys.overspelled + large_keys.overspelled,
        ),
        fresh_keys.overspelled + small_keys.overspelled + large_keys.overspelled == 0,
    ));
    let place = fresh_keys.place();
    let (at, at_m) = (small_keys.place(), large_keys.place());
    out.push(gate(
        "G21",
        "churn",
        "bytes a spelled place",
        (1_000, 100_000),
        (format!("{place:.2}"), format!("{at_m:.2}")),
        &format!("<= 2x a text typed to 1k afresh ({place:.2}); 10k peak: {at:.2}"),
        at <= 2.0 * place && at_m <= 2.0 * place,
    ));
    let [fresh_bytes, at, at_m] = [&fresh, &small, &large].map(per_piece);
    out.push(gate(
        "G21",
        "churn",
        "chunk bytes a surviving piece (reported)",
        sizes,
        (format!("{at:.2}"), format!("{at_m:.2}")),
        &format!("reported, not gated (1k afresh: {fresh_bytes:.2} bytes a piece)"),
        true,
    ));
    Ok(out)
}

/// One insert of `len` chars at `at` of the deployment's head, minted as `counter`'s writer would.
fn inserted(deployment: &Deployment, at: usize, counter: &mut i64) -> Out<Vec<Op>> {
    let head = deployment.field.text();
    let left = at.checked_sub(1).and_then(|index| head.at(index));
    let right = head.at(at);
    let left = left.as_ref().map(|span| Key::char(&span.run, span.off));
    let right = right.as_ref().map(|span| Key::char(&span.run, span.off));
    let minted = mint(
        left.as_ref(),
        right.as_ref(),
        1,
        (Author::device(Who::OWN), TIE),
        counter,
        &deployment.field.router,
    )
    .map_err(fault)?;
    Ok(vec![Op::Insert {
        spans: vec![Span {
            run: minted.run,
            off: minted.off,
            len: 1,
        }],
        text: "k".to_owned(),
    }])
}

/// A text `long` chars long on the deployment and on a device, one insert of another writer's
/// folded and landed so the seed's chunk is cut under the bound; then `n` more at ranks spread
/// over it in an order that scatters them, folded in one call: what that landing cost the device,
/// per insert: its view's steps, and the allocations.
fn landed(long: usize, n: usize) -> Out<(u64, u64)> {
    let seed = ".".repeat(long);
    let mut field = Chars::seed(&seed).map_err(held)?;
    let mut deployment = Deployment::new(&seed, BOUND)?;
    let other = writer(2);
    let mut counter = 0i64;
    let ops = inserted(&deployment, long / 2, &mut counter)?;
    deployment.queue(other, counter, ops);
    let folded = deployment.fold()?;
    field
        .jump(folded.router, &folded.chunks, folded.made, None, &[])
        .map_err(held)?;
    let gap = long / n;
    for at in 0..n {
        let ops = inserted(&deployment, (at * 7_919) % n * gap, &mut counter)?;
        deployment.queue(other, counter, ops);
    }
    let folded = deployment.fold()?;
    let steps = field.view.tree.steps();
    let (usage, jumped) =
        HEAP.measure(|| field.jump(folded.router, &folded.chunks, folded.made, None, &[]));
    jumped.map_err(held)?;
    if field.render() != deployment.field.text().render() {
        return Err(format!(
            "{long} chars, {n} inserts: the device's view is not the head"
        ));
    }
    let n = wide(n);
    Ok((
        (field.view.tree.steps() - steps).div_ceil(n),
        usage.blocks.div_ceil(n),
    ))
}

/// What a keystroke into a text costs: allocations, bytes and elements weighed, and the
/// allocations of each step of `Chars::insert`, `[entries, allocations, bytes]` over the 20.
struct KeystrokeCosts {
    costs: [u64; 3],
    phases: Vec<(&'static str, [u64; 3])>,
    /// The allocations of all the keystrokes together.
    blocks: u64,
    /// The bytes the keystrokes left live, a keystroke.
    resident: i64,
}

/// A text `long` chars long the device installed from the deployment's chunks under the bound,
/// or, `seeded`, holds as its seed: the mean allocations, bytes and elements weighed
/// (`pages::weighed`) of 20 keystrokes at random places.
fn keystrokes(long: usize, seeded: bool) -> Out<KeystrokeCosts> {
    let seed = ".".repeat(long);
    let mut field = Chars::seed(&seed).map_err(held)?;
    if !seeded {
        let mut deployment = Deployment::new(&seed, BOUND)?;
        let mut counter = 0i64;
        let ops = inserted(&deployment, long / 2, &mut counter)?;
        deployment.queue(writer(2), counter, ops);
        let folded = deployment.fold()?;
        field
            .jump(folded.router, &folded.chunks, folded.made, None, &[])
            .map_err(held)?;
    }
    let mut random = Random::new(37);
    let (mut blocks, mut bytes, mut live) = (0, 0, 0);
    let weighed = sequence::chunk::pages::weighed();
    bench_trace::phased();
    bench_trace::phases::clear();
    for _ in 0..20 {
        let at = wide(random.below(long));
        let (usage, typed) = HEAP.measure(|| field.insert(at, "x"));
        typed.map_err(held)?;
        blocks += usage.blocks;
        bytes += usage.allocated;
        live += usage.live;
    }
    let phases = bench_trace::phases::take();
    Ok(KeystrokeCosts {
        costs: [
            blocks.div_ceil(20),
            bytes.div_ceil(20),
            (sequence::chunk::pages::weighed() - weighed).div_ceil(20),
        ],
        phases,
        blocks,
        resident: live / 20,
    })
}

/// The chars walked (`storage::held::WALKED`) a keystroke at the end of the device's own text,
/// typed to `long` chars as one local piece, each keystroke's record read as its store keeps it.
fn typed_at_end(long: usize) -> Out<u64> {
    let mut field = Chars::seed("").map_err(held)?;
    for at in 0..long {
        field.insert(wide(at), "x").map_err(held)?;
    }
    let walked = || storage::held::WALKED.load(std::sync::atomic::Ordering::Relaxed);
    let before = walked();
    for k in 0..100 {
        let counter = field.insert(wide(long + k), "y").map_err(held)?;
        let record = field
            .records
            .get(&counter)
            .ok_or_else(|| "a typed record".to_owned())?;
        field.kept(counter, record).map_err(held)?;
    }
    Ok((walked() - before).div_ceil(100))
}

/// A text `long` chars long the deployment holds in chunks under the bound: the mean elements
/// weighed (`pages::weighed`) and page steps of 20 folds of one keystroke each, at random places.
fn keystroke_folds(long: usize) -> Out<[u64; 2]> {
    let mut deployment = Deployment::new(&".".repeat(long), BOUND)?;
    let mut random = Random::new(41);
    let mut counter = 0i64;
    let (mut weighed, mut steps) = (0, 0);
    for _ in 0..20 {
        let ops = inserted(&deployment, random.below(long), &mut counter)?;
        deployment.queue(writer(2), counter, ops);
        let (was, stepped) = (
            sequence::chunk::pages::weighed(),
            sequence::chunk::pages::steps(),
        );
        deployment.fold()?;
        weighed += sequence::chunk::pages::weighed() - was;
        steps += sequence::chunk::pages::steps() - stepped;
    }
    Ok([weighed.div_ceil(20), steps.div_ceil(20)])
}

/// The `keystroke` rows: a keystroke's bytes, allocations and elements weighed at most 1.6x their
/// floors (the spike's E1: 80 B, 2 allocations, 4 elements an edit weighs), and flat from `n` to
/// `10n`. A keystroke into a seeded text's keyed piece leaves more resident than an edit's 80 B,
/// which is its bytes' floor: the cut tail and the local piece (2 x 40 B, `held::view::Piece`)
/// with their share of a full leaf's 92 B (its `Arc` and header 56 B, the slab's pointer 8 B, its
/// parent's child and count 28 B, over 32 pieces: 5.75 B), the record's 40 B slot and its share
/// of its page's pointer (2 B), and the index's entry for the local piece (8 B): 135.75 B, taken
/// as 135.
fn keystroke_lines() -> Out<Vec<String>> {
    let mut out = Vec::new();
    let sizes = (100_000, 1_000_000);
    let within = |name: &str, unit: &str, (at, at_m): (u64, u64), floor: u64| {
        gate(
            "20",
            name,
            unit,
            sizes,
            (at, at_m),
            &format!("<= 1.6 x {floor}"),
            5 * at.max(at_m) <= 8 * floor,
        )
    };
    for (name, seeded, floor) in [("keystroke", false, 80), ("seeded keystroke", true, 135)] {
        let (small, large) = (keystrokes(100_000, seeded)?, keystrokes(1_000_000, seeded)?);
        println!(
            "{name}: {} and {} bytes left resident a keystroke",
            small.resident, large.resident
        );
        for (size, split) in [(100_000, &small.phases), (1_000_000, &large.phases)] {
            for (phase, [entries, blocks, held]) in split {
                println!(
                    "{name} into {size} chars: {phase}: {} entries, {} allocations, {} bytes allocated a keystroke",
                    entries.div_ceil(20),
                    blocks.div_ceil(20),
                    held.div_ceil(20),
                );
            }
        }
        let named = |costs: &KeystrokeCosts| costs.phases.iter().map(|(_, counts)| counts[1]).sum();
        let (named_small, named_large): (u64, u64) = (named(&small), named(&large));
        out.push(gate(
            "20",
            &format!("{name} steps named"),
            "allocations",
            sizes,
            (named_small.div_ceil(20), named_large.div_ceil(20)),
            &format!(
                "named within 2 of the 20 keystrokes' {} and {}: {named_small} and {named_large}",
                small.blocks, large.blocks
            ),
            small.blocks.saturating_sub(named_small) <= 2
                && large.blocks.saturating_sub(named_large) <= 2
                && named_small <= small.blocks
                && named_large <= large.blocks,
        ));
        let (small, large) = (small.costs, large.costs);
        out.extend(flat(
            "20",
            name,
            sizes,
            &[
                ("allocations", small[0], large[0]),
                ("bytes allocated", small[1], large[1]),
            ],
        ));
        out.push(within(name, "allocations", (small[0], large[0]), 2));
        // The bytes' floor its own gate, so a listed red of it leaves the line's other gates held.
        out.push(within(
            &format!("{name} bytes floor"),
            "bytes allocated",
            (small[1], large[1]),
            floor,
        ));
        out.push(within(name, "elements weighed", (small[2], large[2]), 4));
    }
    let (small, large) = (typed_at_end(1_000)?, typed_at_end(10_000)?);
    out.push(gate(
        "20",
        "typed at the end",
        "chars walked",
        (1_000, 10_000),
        (small, large),
        "<= 2x",
        large <= 2 * small.max(1),
    ));
    let (small, large) = (keystroke_folds(100_000)?, keystroke_folds(1_000_000)?);
    out.push(within(
        "keystroke fold",
        "elements weighed",
        (small[0], large[0]),
        4,
    ));
    out.extend(flat(
        "20",
        "keystroke fold",
        sizes,
        &[("page steps", small[1], large[1])],
    ));
    Ok(out)
}

/// The one chunk a seed's cut reads, as the device's seed hands it over.
struct Seed(Option<Chunk>);

impl Chunks for Seed {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        Ok(self
            .0
            .take()
            .unwrap_or_else(|| Chunk::new(inc, Text::default())))
    }
}

/// A text of `n` chars seeded, its one chunk cut by the fold's finish under the bound the device
/// seeds at (`Chars::seed`): its chunks, and the router entries the cut seated and the
/// allocations it made, a chunk.
fn cut(n: usize) -> Out<(u64, u64, u64)> {
    let run: Run = Rc::from([El::inc(1)].as_slice());
    let chunk = Chunk::new(1, Text::new(vec![Seg::new(run, 0, ".".repeat(n))]));
    let router = Router::new(vec![Entry {
        inc: 1,
        version: 0,
        chars: u32::try_from(n).map_err(|_| "a seed past u32 chars".to_owned())?,
    }]);
    let maps = Maps::default();
    let mut seed = Seed(Some(chunk));
    let (usage, folded) = HEAP.measure(|| {
        let mut fold = Fold::new(Content::Text, router, &maps, &mut seed);
        fold.chunk(1)?;
        fold.finish(&storage::held::BOUND, &mut 1, 0)
    });
    let folded = folded.map_err(fault)?;
    let chunks = wide(folded.router.entries().len()).max(1);
    Ok((
        chunks,
        wide(folded.seated).div_ceil(chunks),
        usage.blocks.div_ceil(chunks),
    ))
}

/// `n` new items, each a map holding a text, written in one write into an empty composed list
/// (docs/spec/fields/kinds.yaml, Composed): the new items its diff looked at to name each written
/// one, and its allocations, an item.
fn composed(n: usize) -> Out<(u64, u64)> {
    let kind = Kind::List(Box::new(Kind::Map(vec![("body".to_owned(), Kind::Text)])));
    let mut field = seeded(kind, &Value::Array(Vec::new()))?;
    let written = Value::Array(
        (0..n)
            .map(|at| Value::Object(Object::from([("body", Value::String(format!("{at:08}")))])))
            .collect(),
    );
    let version = field.sequence;
    let before = sequence::chunk::fold::matched();
    let (usage, edits) = HEAP.measure(|| field.diffed(&written, version, 0));
    if edits.map_err(held)?.len() < n {
        return Err("a composed write that edits fewer texts than it places".to_owned());
    }
    let items = wide(n);
    Ok((
        (sequence::chunk::fold::matched() - before).div_ceil(items),
        usage.blocks.div_ceil(items),
    ))
}

/// A text written whole `n` times, alternating between two values and never answered, so each
/// write strikes the last one's chars, which stay hidden pieces of the view: the tree steps a
/// render and a base take, flat, as both walk only the subtrees that show a char.
fn hidden(n: usize) -> Out<u64> {
    let mut field = Chars::seed("").map_err(held)?;
    let text = |at: usize| {
        let words = if at % 2 == 0 {
            "alpha beta gamma"
        } else {
            "delta epsilon"
        };
        format!("{words} {}", at % 7)
    };
    for at in 0..n {
        let version = field.sequence;
        field
            .write(&Value::String(text(at)), version, 0, Mutation::default())
            .map_err(held)?
            .ok_or("the write authors nothing")?;
    }
    let before = field.view.tree.steps();
    let (rendered, base) = (field.render(), field.base(field.sequence, 0));
    if rendered != text(n - 1) || base != rendered {
        return Err("a render that is not the last write".to_owned());
    }
    Ok(field.view.tree.steps() - before)
}

fn hidden_lines() -> Out<Vec<String>> {
    Ok(flat(
        "Hidden",
        "hidden pieces",
        (3_000, 30_000),
        &[(
            "tree steps a render and base",
            hidden(3_000)?,
            hidden(30_000)?,
        )],
    ))
}

fn composed_lines() -> Out<Vec<String>> {
    let (small, large) = (composed(500)?, composed(5_000)?);
    Ok(flat(
        "Composed",
        "composed inserts",
        (500, 5_000),
        &[
            ("new items looked at an item", small.0, large.0),
            ("allocations an item", small.1, large.1),
        ],
    ))
}

/// `n` branches of three nodes, then one write, folded, that drops the top of every other branch
/// and the middle of the rest and keeps what stood under each: the nodes a version from before it
/// reads other than they stood (docs/spec/fields/held.yaml, Undone).
fn read_back(n: usize) -> Out<u64> {
    const READER: u32 = 1;
    let branch = |at: usize| {
        let leaf = node(3 * at + 2, Vec::new());
        node(3 * at, vec![node(3 * at + 1, vec![leaf])])
    };
    let value = crate::nested::flat(&Value::Array((0..n).map(branch).collect()));
    let mut field = seeded(tree(), &value)?;
    let version = field.sequence;
    field.ack(READER, version);
    let stood = field.read().map_err(held)?;
    let kept = |node: &Value| roots(node.get("children").unwrap_or(&Value::Null));
    let mut written = Vec::with_capacity(n);
    for (at, mut top) in roots(&stood)?.into_iter().enumerate() {
        let middles = kept(&top)?;
        if at % 2 == 0 {
            written.extend(middles);
            continue;
        }
        let leaves: Out<Vec<_>> = middles.iter().map(kept).collect();
        if let Value::Object(top) = &mut top {
            top.insert("children", Value::Array(leaves?.concat()));
        }
        written.push(top);
    }
    let counter = field
        .write(
            &crate::nested::flat(&Value::Array(written)),
            version,
            0,
            Mutation::default(),
        )
        .map_err(held)?
        .ok_or("the write authors nothing")?;
    field.fold(counter).map_err(held)?;
    let (Value::Array(stood), Value::Array(read)) =
        (stood, field.based(version, READER).map_err(held)?)
    else {
        return Err("a tree that reads as no array".to_owned());
    };
    let same = stood.iter().zip(&read).filter(|(a, b)| a == b).count();
    Ok(wide(stood.len().max(read.len()) - same))
}

/// `n` items, then one write, folded, that drops every other item and reverses the rest: the items
/// a version from before it reads other than they stood (docs/spec/fields/held.yaml, Undone).
fn list_back(n: usize) -> Out<u64> {
    const READER: u32 = 1;
    let kind = Kind::List(Box::new(Kind::Map(Vec::new())));
    let item = |at| Value::Object(Object::from([("v", int(at))]));
    let mut field = seeded(kind, &Value::Array((0..n).map(item).collect()))?;
    let version = field.sequence;
    field.ack(READER, version);
    let Value::Array(stood) = field.read().map_err(held)? else {
        return Err("a list that reads as no array".to_owned());
    };
    let written = Value::Array(stood.iter().step_by(2).rev().cloned().collect());
    let counter = field
        .write(&written, version, 0, Mutation::default())
        .map_err(held)?
        .ok_or("the write authors nothing")?;
    field.fold(counter).map_err(held)?;
    let Value::Array(read) = field.based(version, READER).map_err(held)? else {
        return Err("a list that reads as no array".to_owned());
    };
    let same = stood.iter().zip(&read).filter(|(a, b)| a == b).count();
    Ok(wide(stood.len().max(read.len()) - same))
}

/// A chain of `n` nodes and one record that hangs each where it stands, from the top: the nodes
/// the record's fold climbs, a hang.
fn hung(n: usize) -> Out<u64> {
    let nodes = (0..n)
        .map(|at| {
            let mut node = Object::from([("v", int(at))]);
            if let Some(above) = at.checked_sub(1) {
                let above = u32::try_from(above).map_err(|_| "a chain past u32".to_owned())?;
                node.insert("parent", Value::Float64(f64::from(above)));
            }
            Ok(Value::Object(node))
        })
        .collect::<Out<Vec<_>>>()?;
    let field = seeded(tree(), &Value::Array(nodes))?;
    let root = field.containers.values().next().ok_or("no container")?;
    let mut head = root.head.clone();
    let mut entries: Vec<_> = head
        .ids
        .values()
        .flat_map(|ids| ids.entries.iter())
        .collect();
    entries.sort_by_key(|placed| placed.id.counter);
    let ops: Vec<Op> = entries
        .iter()
        .map(|placed| Op::Hang {
            id: placed.id,
            parent: placed.node.as_ref().and_then(|node| node.parent),
            span: Span {
                run: Run::clone(&placed.run),
                off: placed.off,
                len: 1,
            },
        })
        .collect();
    if ops.len() != n {
        return Err(format!("a chain of {n} holds {} nodes", ops.len()));
    }
    let (router, maps, index) = (head.router.clone(), head.maps.clone(), head.index.clone());
    let mut fold = Fold::new(Content::Tree, router, &maps, &mut head).indexed(index);
    if fold.record(&ops, &[0]).map_err(fault)?.is_some() {
        return Err("a refused record".to_owned());
    }
    let folded = fold
        .finish(&storage::held::BOUND, &mut 1, 0)
        .map_err(fault)?;
    Ok(wide(folded.climbed).div_ceil(wide(n)))
}

fn read_back_lines() -> Out<Vec<String>> {
    let back = |name, unit, small, large| {
        let pass = small == 0 && large == 0;
        gate(
            "Undone",
            name,
            unit,
            (10, 1_000),
            (small, large),
            "= 0",
            pass,
        )
    };
    let mut out = vec![
        back(
            "tree read back",
            "nodes read other than they stood",
            read_back(10)?,
            read_back(1_000)?,
        ),
        back(
            "list read back",
            "items read other than they stood",
            list_back(10)?,
            list_back(1_000)?,
        ),
    ];
    out.extend(flat(
        "Cycle",
        "chain hung",
        (100, 1_000),
        &[("nodes climbed a hang", hung(100)?, hung(1_000)?)],
    ));
    Ok(out)
}

/// What a write of a value of `n` bytes allocates into an empty field of each kind, and the
/// value's encoding's size.
fn leaves(n: usize) -> Out<Vec<(&'static str, heap::Usage, u64)>> {
    let value = Value::Bytes(vec![7; n]);
    let size = wide(value.encode().len());
    let mut map = Object::with_capacity(1);
    map.insert("k", value.clone());
    let mut tree_node = Object::with_capacity(1);
    tree_node.insert("v", value.clone());
    let mut out = Vec::new();
    for (name, kind, written) in [
        ("set add", Kind::Set, Value::Array(vec![value.clone()])),
        ("map assign", Kind::Map(Vec::new()), Value::Object(map)),
        (
            "list insert",
            Kind::List(Box::new(Kind::Value)),
            Value::Array(vec![value]),
        ),
        (
            "tree node",
            tree(),
            Value::Array(vec![Value::Object(tree_node)]),
        ),
    ] {
        let mut field = Containers::empty(kind).map_err(held)?;
        field.freshen().map_err(held)?;
        let version = field.sequence;
        let (usage, wrote) =
            HEAP.measure(|| field.write(&written, version, 0, Mutation::default()));
        wrote.map_err(held)?.ok_or("the write authors nothing")?;
        out.push((name, usage, size));
    }
    Ok(out)
}

fn leaf_lines(n: usize) -> Out<Vec<String>> {
    // The first set add on a thread makes 2 allocations no later one makes, at every size from
    // 200 B to 100 KB: unwarmed, the size measured first read 49 and the second 47.
    leaves(n)?;
    let (small, large) = (leaves(n)?, leaves(10 * n)?);
    let mut out = Vec::new();
    for ((name, small, small_size), (_, large, large_size)) in small.into_iter().zip(large) {
        let copies = match name {
            // The pending record is the write kept until it lands (docs/spec/principles.yaml,
            // NoLoss), so it is the floor: the record and the held slot are two copies. A tree
            // node's placement and a set add's index key, spelled once and kept until the adds are
            // ordered, are the third.
            "tree node" | "set add" => 3,
            _ => 2,
        };
        let grown = large_size.saturating_sub(small_size);
        let bound = format!("<= {copies}x the encoding's growth");
        let sizes = (wide(n), wide(10 * n));
        for (unit, at, at_m) in [
            ("bytes allocated", small.allocated, large.allocated),
            ("peak bytes", small.peak, large.peak),
        ] {
            out.push(gate(
                "Q10",
                name,
                unit,
                sizes,
                (at, at_m),
                &bound,
                at_m.saturating_sub(at) <= copies * grown,
            ));
        }
        out.push(gate(
            "Q10",
            name,
            "allocations",
            sizes,
            (small.blocks, large.blocks),
            "equal",
            small.blocks == large.blocks,
        ));
    }
    Ok(out)
}

/// A list of 100 values rotated, or a tree of 100 roots whose last moves under the first and back,
/// by `n` writes each folded into the head and flushed offline: the bytes of the documents the
/// store holds after them, and those of the pending records it keeps beside them.
fn retained(tree_shape: bool, n: usize) -> Out<(u64, u64)> {
    const LIVE: usize = 100;
    let nodes = |moved: bool| -> Value {
        let mut roots: Vec<Value> = (0..LIVE).map(|at| node(at, Vec::new())).collect();
        if moved {
            let last = roots.pop().unwrap_or(Value::Null);
            roots[0] = node(0, vec![last]);
        }
        crate::nested::flat(&Value::Array(roots))
    };
    let mut field = if tree_shape {
        seeded(tree(), &nodes(false))?
    } else {
        seeded(
            Kind::List(Box::new(Kind::Value)),
            &Value::Array((0..LIVE).map(int).collect()),
        )?
    };
    let mut docs = std::collections::BTreeMap::new();
    let mut records = std::collections::BTreeMap::new();
    for at in 0..n {
        let written = if tree_shape {
            nodes(at % 2 == 0)
        } else {
            Value::Array((0..LIVE).map(|item| int((item + at + 1) % LIVE)).collect())
        };
        let version = field.sequence;
        let counter = field
            .write(&written, version, 0, Mutation::default())
            .map_err(held)?
            .ok_or("the write authors nothing")?;
        field.fold(counter).map_err(held)?;
        let flush = field.flush().map_err(held)?;
        for (number, doc, inc, bytes) in flush.docs {
            let key = format!("{number}:{doc:?}:{inc:?}");
            match bytes {
                Some(bytes) => docs.insert(key, bytes.len()),
                None => docs.remove(&key),
            };
        }
        for (dot, bytes) in flush.records {
            let key = format!("{dot:?}");
            match bytes {
                Some(bytes) => records.insert(key, bytes.len()),
                None => records.remove(&key),
            };
        }
    }
    let sum = |held: &std::collections::BTreeMap<String, usize>| wide(held.values().sum());
    Ok((sum(&docs), sum(&records)))
}

/// The documents' bytes of each shape after 100, 1,000 and 10,000 writes, printed as a size
/// report; run alone (`chunk laws retained`), for 10,000 writes a shape fold and flush in turn.
fn retained_report() -> Out<()> {
    const SIZES: [usize; 3] = [100, 1_000, 10_000];
    for (name, tree_shape) in [("list rotations", false), ("tree moves", true)] {
        let mut held = Vec::new();
        for n in SIZES {
            held.push(retained(tree_shape, n)?);
        }
        println!(
            "{}",
            serde_json::json!({
                "report": format!("chunk retained {name}"),
                "live": 100,
                "writes": SIZES,
                "document bytes": held.iter().map(|at| at.0).collect::<Vec<_>>(),
                "pending record bytes": held.iter().map(|at| at.1).collect::<Vec<_>>(),
            })
        );
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "the laws in the order they print, each at its two sizes"
)]
fn lines() -> Out<Vec<String>> {
    let mut out = Vec::new();
    out.extend(flat(
        "Q7",
        "assigns",
        (100, 1_000),
        &[("allocations", assigns(100)?, assigns(1_000)?)],
    ));
    out.extend(flat(
        "Q8",
        "members",
        (500, 5_000),
        &[("allocations", members(500)?, members(5_000)?)],
    ));
    out.extend(flat(
        "Q17",
        "plain appends",
        (800, 8_000),
        &[("allocations", appends(800)?, appends(8_000)?)],
    ));
    let (small, large) = (places(600)?, places(6_000)?);
    out.extend(flat(
        "Q15",
        "tree place",
        (600, 6_000),
        &[
            ("allocations", small.blocks, large.blocks),
            ("bytes allocated", small.bytes, large.bytes),
        ],
    ));
    let (small, large) = (appended(100)?, appended(8_192)?);
    out.extend(flat(
        "G19",
        "list append",
        (100, 8_192),
        &[("documents written", small.0, large.0)],
    ));
    out.push(gate(
        "G19",
        "list append",
        "bytes written",
        (100, 8_192),
        (small.1, large.1),
        "<= documents x the largest",
        small.1 <= small.0 * small.2 && large.1 <= large.0 * large.2,
    ));
    let (small, large) = (moved(1_000)?, moved(10_000)?);
    out.extend(flat(
        "G20",
        "tree move",
        (1_000, 10_000),
        &[
            ("allocations", small.blocks, large.blocks),
            ("bytes allocated", small.bytes, large.bytes),
            ("documents written", small.docs, large.docs),
        ],
    ));
    out.push(gate(
        "G20",
        "tree move",
        "bytes written",
        (1_000, 10_000),
        (small.written, large.written),
        "<= documents x the largest",
        small.written <= small.docs * small.largest && large.written <= large.docs * large.largest,
    ));
    let (small, large) = (local(1_000)?, local(10_000)?);
    out.extend(flat(
        "Unreplicated",
        "local fold",
        (1_000, 10_000),
        &[
            ("bytes allocated a write", small.0, large.0),
            ("bytes written a write", small.1, large.1),
        ],
    ));
    let ((small, pages), (large, pages_m)) = (paged(10_000)?, paged(100_000)?);
    let (log, log_m) = (pages.max(2).ilog2(), pages_m.max(2).ilog2());
    out.push(gate(
        "Unreplicated",
        "page steps",
        "page steps a write",
        (10_000, 100_000),
        (small, large),
        &format!("<= 2 x {small} / log2 {pages} documents x log2 {pages_m} documents"),
        large * u64::from(log) <= 2 * small * u64::from(log_m),
    ));
    let (small, large) = (pending(1_000)?, pending(10_000)?);
    out.extend(flat(
        "Born",
        "pending inserts",
        (1_000, 10_000),
        &[
            ("allocations a write", small.0, large.0),
            ("bytes allocated a write", small.1, large.1),
        ],
    ));
    out.extend(churn()?);
    out.extend(keystroke_lines()?);
    let (small, large) = (landed(100_000, 18)?, landed(100_000, 180)?);
    out.extend(flat(
        "S1",
        "scatter",
        (18, 180),
        &[
            ("view steps", small.0, large.0),
            ("allocations", small.1, large.1),
        ],
    ));
    let (small, large) = (landed(3_000_000, 10)?, landed(3_000_000, 100)?);
    out.extend(flat(
        "S3",
        "paged",
        (10, 100),
        &[
            ("view steps", small.0, large.0),
            ("allocations", small.1, large.1),
        ],
    ));
    let (small, large) = (cut(1 << 20)?, cut(10 << 20)?);
    out.extend(flat(
        "Born",
        "seed cut",
        (small.0, large.0),
        &[
            ("entries seated a chunk", small.1, large.1),
            ("allocations a chunk", small.2, large.2),
        ],
    ));
    out.extend(leaf_lines(1_000)?);
    out.extend(composed_lines()?);
    out.extend(hidden_lines()?);
    out.extend(read_back_lines()?);
    Ok(out)
}

/// Prints every law's lines; red when any is.
/// Every law, or with `keystroke` the keystroke rows alone.
pub(super) fn run(only: Option<&str>) -> Out<()> {
    let lines = match only {
        None => lines()?,
        Some("keystroke") => keystroke_lines()?,
        Some("composed") => composed_lines()?,
        Some("hidden") => hidden_lines()?,
        Some("undone") => read_back_lines()?,
        Some("retained") => {
            return retained_report();
        }
        Some(other) => return Err(format!("chunk laws: no row {other}")),
    };
    let red: Vec<&String> = lines
        .iter()
        .filter(|line| line.ends_with("\"pass\":false}"))
        .collect();
    for line in &lines {
        println!("{line}");
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk laws: {} red", red.len()))
    }
}
