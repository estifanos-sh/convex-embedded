//! Lane 7's gate (arch/writers build5.md, `wreplica`): the device's held field under hybrid H
//! (`storage::held`), counted in process at N and 10N. Each line is one row; a row is red when a
//! per-operation count at 10N passes 3x its count at N (`docs/spec/fields/cost.yaml`, Grown).
//!
//! - `install`: a head typed by ten writers into a router of chunks, installed on a device;
//! - `view`: keystrokes and deletes at random places over the installed head;
//! - `read`: the view rendered;
//! - `pending`: 1,000 and 10,000 offline records held as anchors over a 2,000-char seed;
//! - `refused`: every tenth of 1,000 and 10,000 sent records refused;
//! - `follow` (alone): 1,000 and 10,000 sent records left in one batch under as many unsent
//!   ones, unlanded, refused and unkeyed;
//! - `feed`: another writer's folds landing as clean jumps on a 10,000 and a 100,000-char head;
//! - `nest`: 100 and 1,000 offline writes each nested in the one before (build2.md §7);
//! - `kinds`: every kind's held field, written, jumped and reopened (`heldkinds`);
//! - `runs`: a write, mint, landing and forget over a run of 10,000 and 100,000 chars
//!   (`heldruns`).
//!
//! Memory is reported, never gated: resident bytes are the counting allocator's live bytes the
//! held state adds, peak its high-water above them.

use remote::held::{Code, Fields, Held, Verdict};
use sequence::chunk::fold::Bound;
use sequence::chunk::key::{Author, Key, Who, levels};
use sequence::chunk::mint::mint;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::text::Span;
use sequence::chunk::writers::Writers;
use serde_json::{Value, json};
use storage::held::{Cell, Chars, ROW_BOUND, State};
use storage::{EmbeddedStore, FieldAt, StoreSchema};

use super::replica::Deployment;
use super::world::{Container, Out, Random, fault, ratio, writer};
use crate::HEAP;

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

/// A head of about `chars` chars: half a seed, half typed by ten writers in runs of five chars at
/// random places, folded a hundred records at a time.
fn typed(chars: usize, random: &mut Random) -> Out<Container> {
    let mut field = Container::new(&".".repeat(chars / 2), BOUND)?;
    let mut writers = Writers::default();
    let mut counters = [0i64; 10];
    let mut typed = 0;
    while typed < chars / 2 {
        let head = field.text();
        let n = head.chars();
        let mut records = Vec::new();
        for _ in 0..100 {
            let who = random.below(10);
            let at = random.below(n + 1);
            let left = at.checked_sub(1).and_then(|index| head.at(index));
            let right = head.at(at);
            let left_key = left.as_ref().map(|span| Key::char(&span.run, span.off));
            let right_key = right.as_ref().map(|span| Key::char(&span.run, span.off));
            let counter = counters.get_mut(who).ok_or("writer")?;
            let minted = mint(
                left_key.as_ref(),
                right_key.as_ref(),
                5,
                (Author::device(Who::OWN), writer(who).tie()),
                counter,
                &field.router,
            )
            .map_err(fault)?;
            records.push((
                writer(who),
                vec![Op::Insert {
                    spans: vec![Span {
                        run: minted.run,
                        off: minted.off,
                        len: 5,
                    }],
                    text: "abcde".to_owned(),
                }],
            ));
            typed += 5;
        }
        let refs: Vec<_> = records
            .iter()
            .map(|(writer, ops)| (std::slice::from_ref(writer), ops.as_slice()))
            .collect();
        field.fold(&refs, &mut writers)?;
    }
    Ok(field)
}

fn steps(field: &Chars) -> u64 {
    field.view.tree.steps()
}

#[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
fn per(n: u64, d: usize) -> f64 {
    (n as f64 / d.max(1) as f64 * 100.0).round() / 100.0
}

fn install(chars: usize) -> Out<(Value, Chars)> {
    let mut random = Random::new(7);
    let deployment = typed(chars, &mut random)?;
    let head = deployment.text();
    let chars_live = head.chars();
    let mut stored = 0;
    let mut chunks = Vec::new();
    for entry in deployment.router.entries() {
        if let Some(chunk) = deployment.store.chunks.get(&entry.inc) {
            stored += chunk.encode().map_err(fault)?.len();
            chunks.push(chunk.clone());
        }
    }
    let router = deployment.router.clone();
    let maps = sequence::chunk::map::Maps::default();
    let (usage, field) = HEAP.measure(|| Chars::install(router, &chunks, maps));
    let field = field.map_err(held)?;
    if field.render() != head.render() {
        return Err(format!("install at {chars}: the view is not the head"));
    }
    let resident = usize::try_from(usage.live).unwrap_or(0);
    let line = json!({
        "held": "install",
        "chars": chars_live,
        "segments": head.segs.len(),
        "incarnations": deployment.router.entries().len(),
        "compared/segment": per(field.view.compared, head.segs.len()),
        "steps/segment": per(steps(&field), head.segs.len()),
        "chunkBytes/liveChar": ratio(stored, chars_live),
        "residentBytes/liveChar": ratio(resident, chars_live),
        "peakBytes/liveChar": ratio(usize::try_from(usage.peak).unwrap_or(0), chars_live),
        "pieces": field.view.tree.units(),
        "residentBytes/piece": ratio(resident, field.view.tree.units()),
        "treeBytes/piece": ratio(field.view.tree.heap(), field.view.tree.units()),
        "rekeys": deployment.rekeys,
    });
    Ok((line, field))
}

fn view(field: &mut Chars, ops: usize) -> Out<Value> {
    let mut random = Random::new(11);
    let (compared, steps0) = (field.view.compared, steps(field));
    for index in 0..ops {
        let n = field.view.total().shown;
        let at = random.below(usize::try_from(n).unwrap_or(0));
        let at = u64::try_from(at).unwrap_or(0);
        if index % 4 == 3 && n > 0 {
            field.delete(at, 1).map_err(held)?;
        } else {
            field.insert(at, "x").map_err(held)?;
        }
    }
    let rendered = field.render();
    Ok(json!({
        "held": "view",
        "ops": ops,
        "compared/op": per(field.view.compared - compared, ops),
        "steps/op": per(steps(field) - steps0, ops),
        "shown": rendered.chars().count(),
    }))
}

fn read(field: &Chars) -> Value {
    let before = steps(field);
    let (usage, rendered) = HEAP.measure(|| field.render());
    let chars = rendered.chars().count();
    json!({
        "held": "read",
        "chars": chars,
        "steps/char": per(steps(field) - before, chars),
        "pieces/char": per(field.view.tree.units() as u64, chars),
        "allocated/char": per(usage.allocated, chars),
    })
}

fn pending(records: usize) -> Out<Value> {
    let mut random = Random::new(13);
    let mut field = Chars::seed(&".".repeat(2000)).map_err(held)?;
    let (compared, steps0) = (field.view.compared, steps(&field));
    let tree0 = field.view.tree.heap();
    let (usage, done) = HEAP.measure(|| -> Out<()> {
        for index in 0..records {
            let n = usize::try_from(field.view.total().shown).unwrap_or(0);
            let at = u64::try_from(random.below(n + 1)).unwrap_or(0);
            if index % 5 == 4 && at > 0 {
                field.delete(at - 1, 1).map_err(held)?;
            } else {
                field.insert(at, "y").map_err(held)?;
            }
        }
        Ok(())
    });
    done?;
    let stored: usize = field
        .records
        .iter()
        .map(|(counter, record)| {
            field
                .encode(counter, record)
                .map_or_default(|bytes| bytes.len())
        })
        .sum();
    let records_bytes = usize::try_from(HEAP.measure(|| field.records.clone()).0.live).unwrap_or(0);
    let tree_bytes = field.view.tree.heap() - tree0;
    let (minting, compared_minting) = (steps(&field), field.view.compared);
    let (authored, compared_authored) = (minting - steps0, compared_minting - compared);
    let mut sweeps = 0;
    loop {
        let sweep = field.mint(64, None).map_err(held)?;
        if sweep.minted.is_empty() {
            break;
        }
        sweeps += 1;
        let count = field.size(ROW_BOUND).map_err(held)?;
        field.send(count);
    }
    Ok(json!({
        "mintSteps/record": per(steps(&field) - minting, records),
        "mintCompared/record": per(field.view.compared - compared_minting, records),
        "sweeps": sweeps,
        "held": "pending",
        "records": records,
        "compared/record": per(compared_authored, records),
        "steps/record": per(authored, records),
        "storedBytes/record": ratio(stored, records),
        "residentBytes/record": ratio(usize::try_from(usage.live).unwrap_or(0), records),
        "peakBytes/record": ratio(usize::try_from(usage.peak).unwrap_or(0), records),
        "treeBytes/record": ratio(tree_bytes, records),
        "recordsBytes/record": ratio(records_bytes, records),
        "pieceSize": size_of::<storage::held::Piece>(),
        "recordSize": size_of::<storage::held::Record>(),
        "insertSize": size_of::<storage::held::Insert>(),
        "pieces": field.view.tree.units(),
    }))
}

/// `records` offline records over a 2,000-char seed, minted and sent, then every tenth refused:
/// each refusal leaves the view what its record touched.
fn refused(records: usize) -> Out<Value> {
    let mut random = Random::new(23);
    let mut field = Chars::seed(&".".repeat(2000)).map_err(held)?;
    for index in 0..records {
        let n = usize::try_from(field.view.total().shown).unwrap_or(0);
        let at = u64::try_from(random.below(n + 1)).unwrap_or(0);
        if index % 5 == 4 && at > 0 {
            field.delete(at - 1, 1).map_err(held)?;
        } else {
            field.insert(at, "y").map_err(held)?;
        }
    }
    while !field.mint(64, None).map_err(held)?.minted.is_empty() {
        let count = field.size(ROW_BOUND).map_err(held)?;
        field.send(count);
    }
    let counters: Vec<i64> = field
        .records
        .iter()
        .map(|(counter, _)| counter)
        .step_by(10)
        .collect();
    let (steps0, compared0) = (steps(&field), field.view.compared);
    for counter in &counters {
        field.refuse(&[*counter]).map_err(held)?;
    }
    Ok(json!({
        "held": "refused",
        "records": records,
        "refused": counters.len(),
        "steps/refusal": per(steps(&field) - steps0, counters.len()),
        "compared/refusal": per(field.view.compared - compared0, counters.len()),
    }))
}

/// How [`followed`] takes its sent records out: in one batch through each path a batch of
/// refusals reaches, or one by one, the control each batch must equal.
#[derive(Clone, Copy)]
enum Leave {
    /// docs/spec/fields/log.yaml, Unlanded: `Chars::unlanded`.
    Unlanded,
    /// `Field::refuse`: a cut, a refused commit's records, retractions and a seeded field's.
    Refused,
    /// `Field::unkey`: a retaken writer's records, each with the image it showed.
    Unkeyed,
    Each,
    /// `Held::verdicts`: every record of one call answered refused.
    Verdicts,
}

impl Leave {
    const fn name(self) -> &'static str {
        match self {
            Self::Unlanded => "unlanded",
            Self::Refused => "refused",
            Self::Unkeyed => "unkeyed",
            Self::Each => "each",
            Self::Verdicts => "verdicts",
        }
    }
}

/// The call on the wire of every unsent record of `field`, minted as the push lane mints them.
fn fly(flown: &mut Held, field: Chars) -> Out<Chars> {
    let entries: Vec<(String, i64)> = field
        .records
        .iter()
        .map(|(counter, _)| (VERDICTED.to_owned(), counter))
        .collect();
    flown.hold(VERDICTED);
    for (_, counter) in &entries {
        flown.author(VERDICTED, *counter, 1);
    }
    let mut fields = Fields::new();
    fields.insert(
        VERDICTED.to_owned(),
        storage::held::Field::Text(Box::new(field)),
    );
    let mut cursor = None;
    for (name, counter) in &entries {
        flown
            .minted(&mut fields, name, *counter, &mut cursor)
            .map_err(|error| error.to_string())?;
    }
    flown
        .fly(&mut fields, &entries, false)
        .map_err(|error| error.to_string())?;
    let Some(storage::held::Field::Text(flying)) = fields.remove(VERDICTED) else {
        return Err("a text field".to_owned());
    };
    Ok(*flying)
}

/// `records` one-char inserts over a 2,000-char seed, minted and sent, then a started answer
/// born from another value realigns the seed (each sent record's chars local again), then as many
/// unsent inserts typed over them: every sent record leaves as `leave` takes it. A refusal walks
/// the records after it to keep their images and to find the unsent inserts that followed its
/// chars. The field it leaves, and each record's image where `leave` keeps them.
fn followed(records: usize, leave: Leave) -> Out<(Value, Vec<String>)> {
    let seed = ".".repeat(2000);
    let mut random = Random::new(29);
    let mut field = Chars::seed(&seed).map_err(held)?;
    let typed = |field: &mut Chars, random: &mut Random, char: &str| -> Out<()> {
        for _ in 0..records {
            let n = usize::try_from(field.view.total().shown).unwrap_or(0);
            let at = u64::try_from(random.below(n + 1)).unwrap_or(0);
            field.insert(at, char).map_err(held)?;
        }
        Ok(())
    };
    typed(&mut field, &mut random, "y")?;
    let mut flown = Held::new(writer(0));
    if matches!(leave, Leave::Verdicts) {
        field = fly(&mut flown, field)?;
    } else {
        while !field.mint(64, None).map_err(held)?.minted.is_empty() {
            let count = field.size(ROW_BOUND).map_err(held)?;
            field.send(count);
        }
    }
    let sent: Vec<i64> = field.records.iter().map(|(counter, _)| counter).collect();
    let (router, chunks, _) =
        Chars::first(&format!(",{}", &seed[1..]), &storage::held::BOUND).map_err(held)?;
    field.realign(&router, &chunks).map_err(held)?;
    typed(&mut field, &mut random, "z")?;
    let (walked, steps0) = (field.work.walked, steps(&field));
    let mut field = storage::held::Field::Text(Box::new(field));
    let refusal = storage::StorageError::IncompatibleStore("refused".to_owned());
    let mut state = Vec::new();
    match leave {
        Leave::Unlanded => {
            if let Some(chars) = field.chars_mut() {
                chars.unlanded(&sent).map_err(held)?;
            }
        }
        Leave::Refused => field.refuse(&sent).map_err(held)?,
        Leave::Unkeyed => {
            for unkeyed in field.unkey(&sent, &refusal).map_err(held)? {
                state.push(format!("{}:{:?}", unkeyed.counter, unkeyed.shown));
            }
        }
        Leave::Each => {
            for counter in &sent {
                let shown = field.image(*counter).map_err(held)?;
                state.push(format!("{counter}:{shown:?}"));
                field.refuse(&[*counter]).map_err(held)?;
            }
        }
        Leave::Verdicts => {
            let mut fields = Fields::new();
            fields.insert(VERDICTED.to_owned(), field);
            let verdicts = vec![Verdict::Refused(Code::Rejected); sent.len()];
            flown
                .verdicts(&mut fields, 1, verdicts)
                .map_err(|error| error.to_string())?;
            let Some(left) = fields.remove(VERDICTED) else {
                return Err("a text field".to_owned());
            };
            field = left;
        }
    }
    let storage::held::Field::Text(field) = field else {
        return Err("a text field".to_owned());
    };
    let left = field.records.len();
    state.push(field.render());
    for (counter, record) in field.records.iter() {
        state.push(format!(
            "{counter}:{:?}",
            field.encode(counter, record).map_err(held)?
        ));
    }
    Ok((
        json!({
            "held": "follow",
            "leave": leave.name(),
            "records": records,
            "refused": sent.len(),
            "left": left,
            "walked/refusal": per(field.work.walked - walked, sent.len()),
            "steps/refusal": per(steps(&field) - steps0, sent.len()),
        }),
        state,
    ))
}

/// The [`followed`] gate: at 1,000 and 10,000 records, each refusal of a batch, by each path,
/// walks within 3x of its count at 1,000, and at 1,000 each batch leaves the field as refusing
/// them one by one does (the unkeyed batch with the images refusing each kept).
const VERDICTED: &str = "body";

fn follow() -> Out<()> {
    let mut red = Vec::new();
    for leave in [
        Leave::Unlanded,
        Leave::Refused,
        Leave::Unkeyed,
        Leave::Verdicts,
    ] {
        let mut first = None;
        for records in [1000, 10_000] {
            let (line, state) = followed(records, leave)?;
            println!("{line}");
            let name = leave.name();
            if records == 1000 {
                let (_, mut control) = followed(records, Leave::Each)?;
                if !matches!(leave, Leave::Unkeyed) {
                    control.retain(|line| !line.contains(":String("));
                }
                if state != control {
                    red.push(format!(
                        "{name} {records}: the batch leaves another field than refusing each"
                    ));
                }
            }
            if line["left"] != json!(records) {
                red.push(format!(
                    "{name} {records}: {} left, not the {records} unsent",
                    line["left"]
                ));
            }
            let walked = line["walked/refusal"].as_f64().unwrap_or(f64::NAN);
            match first {
                None => first = Some(walked),
                Some(few) if walked.is_nan() || walked > f64::max(few, 1.0) * 3.0 => {
                    red.push(format!(
                        "{name} {records}: {walked} records walked a refusal against {few} at 1,000"
                    ));
                }
                Some(_) => {}
            }
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk held follow: {}", red.join("; ")))
    }
}

/// Each cell of the view in order, shown or hidden: its key or its record's char, and its hides.
fn cells(field: &Chars) -> Vec<(Cell, u32)> {
    let mut out = Vec::new();
    for piece in field.view.pieces() {
        if piece.state() == State::Gap {
            continue;
        }
        for handle in piece.first..piece.first + piece.len {
            let Ok((cell, _)) = field.cell(handle) else {
                continue;
            };
            out.push((cell, piece.hidden));
        }
    }
    out
}

/// What a field's flushes wrote to its store.
#[derive(Default)]
struct Written {
    flushes: usize,
    records: usize,
    docs: usize,
    bytes: usize,
}

impl Written {
    fn flush(&mut self, store: &EmbeddedStore, field: &mut Chars) -> Out<()> {
        let flush = field.flush().map_err(held)?;
        self.flushes += 1;
        self.records += flush.records.len();
        self.docs += flush.docs.len();
        self.bytes += flush.head.len()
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
        store.held().write(AT, &flush).map_err(held)
    }
}

const AT: FieldAt<'static> = FieldAt::new("notes", "notes|row", "body");

pub(super) fn opened(db: &str) -> Out<EmbeddedStore> {
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = EmbeddedStore::open(db, "", "identity", [9; 32], crate::KEY, now).map_err(held)?;
    store
        .migration()
        .prepare(&StoreSchema {
            hash: "f".repeat(64),
            tables: Vec::new(),
        })
        .map_err(held)?;
    Ok(store)
}

/// A field held in a store through `records` offline edits, flushed every 64 as a call's fence
/// does, with a call of 64 minted records folded by the deployment every 512 (its chunks changed
/// and re-keyed, its records forgotten while later ones still anchor on them), then half of
/// what is left minted by a call that crashed past its fence: the store closed and opened again,
/// and the field read back from it. Red unless the reopened view holds the live view's cells
/// with the same hides and the same pending records, phases and rows.
#[expect(
    clippy::too_many_lines,
    reason = "a harness: the edits, the deployment's calls, the reopen and the comparison in order"
)]
fn reopen(records: usize) -> Out<Value> {
    let mut random = Random::new(17);
    let seed = ".".repeat(2000);
    let dir = std::env::temp_dir().join(format!("bench-held-reopen-{records}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let store = opened(&db)?;
    let mut written = Written::default();
    let mut field = Chars::seed(&seed).map_err(held)?;
    let mut deployment = Deployment::new(&seed, BOUND)?;
    let me = writer(1);
    field.tie = me.tie();
    let mut folded_records = 0;
    let (mut jumps, mut jumped_wrong) = (0usize, 0usize);
    for index in 0..records {
        let n = usize::try_from(field.view.total().shown).unwrap_or(0);
        let at = u64::try_from(random.below(n + 1)).unwrap_or(0);
        if index % 5 == 4 && at > 0 {
            field.delete(at - 1, 1).map_err(held)?;
        } else {
            field.insert(at, "y").map_err(held)?;
        }
        if index % 512 == 511 {
            field.mint(64, None).map_err(held)?;
            let count = field.size(ROW_BOUND).map_err(held)?;
            for (counter, ops) in field.send(count) {
                if !deployment.check(me, &ops)? {
                    return Err(format!("reopen {records}: an honest record refused"));
                }
                deployment.queue(me, counter, ops);
            }
            let folded = deployment.fold()?;
            let own = folded.records.first().map(|(own, _, _, _)| *own);
            let before = field.render();
            field
                .jump(
                    folded.router.clone(),
                    &folded.chunks,
                    folded.made.clone(),
                    own,
                    &folded
                        .records
                        .iter()
                        .map(|(_, _, counter, _)| *counter)
                        .collect::<Vec<_>>(),
                )
                .map_err(held)?;
            for (_, _, counter, _) in &folded.records {
                field.forget(*counter).map_err(held)?;
                folded_records += 1;
            }
            jumps += 1;
            if field.render() != before {
                jumped_wrong += 1;
            }
        }
        if index % 64 == 63 {
            written.flush(&store, &mut field)?;
        }
    }
    field.mint(field.records.len() / 2, None).map_err(held)?;
    written.flush(&store, &mut field)?;
    store.close().map_err(held)?;
    drop(store);
    let store = opened(&db)?;
    let stored = store
        .held()
        .read(AT)
        .map_err(held)?
        .ok_or("no held field stored")?;
    let saved = storage::held::Saved::decode(&stored).map_err(held)?;
    let (usage, opened) = HEAP.measure(|| Chars::open(&saved));
    let opened = opened.map_err(held)?;
    let pending = |field: &Chars| -> Vec<(i64, storage::held::Phase, Vec<Op>)> {
        field
            .records
            .iter()
            .map(|(counter, record)| (counter, record.stage.phase(), record.row().to_vec()))
            .collect()
    };
    let same = opened.render() == field.render()
        && cells(&opened) == cells(&field)
        && pending(&opened) == pending(&field)
        && (opened.offs, opened.counter, opened.own) == (field.offs, field.counter, field.own);
    let stored = saved
        .records
        .iter()
        .map(|kept| kept.encode().map(|bytes| bytes.len()))
        .sum::<Result<usize, _>>()
        .map_err(held)?;
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&dir).ok();
    Ok(json!({
        "held": "reopen",
        "records": records,
        "pending": field.records.len(),
        "folded": folded_records,
        "minted": field.records.values().filter(|record| record.stage.phase() != storage::held::Phase::Local).count(),
        "rekeys": deployment.field.rekeys,
        "jumps": jumps,
        "jumpedWrong": jumped_wrong,
        "same": same,
        "flushes": written.flushes,
        "recordsWritten/record": per(written.records as u64, records),
        "docsWritten/flush": per(written.docs as u64, written.flushes),
        "bytesWritten/record": ratio(written.bytes, records),
        "chunksRead": saved.chunks.len(),
        "steps/record": per(steps(&opened), records),
        "compared/record": per(opened.view.compared, records),
        "storedBytes/record": ratio(stored, records),
        "residentBytes/record": ratio(usize::try_from(usage.live).unwrap_or(0), records),
        "peakBytes/record": ratio(usize::try_from(usage.peak).unwrap_or(0), records),
    }))
}

/// Another writer's keystrokes landing on a device holding a head of `chars` chars: each fold of
/// its records reaches the device as a clean jump, which costs what the landing touched.
fn feed(chars: usize) -> Out<Value> {
    let mut random = Random::new(19);
    let seed = ".".repeat(chars);
    let mut field = Chars::seed(&seed).map_err(held)?;
    let mut deployment = Deployment::new(&seed, BOUND)?;
    let other = writer(2);
    let mut counter = 0i64;
    let landings = 200;
    let (steps0, compared0) = (steps(&field), field.view.compared);
    for _ in 0..landings {
        for _ in 0..5 {
            let head = deployment.field.text();
            let at = random.below(head.chars() + 1);
            let left = at.checked_sub(1).and_then(|index| head.at(index));
            let right = head.at(at);
            let left_key = left.as_ref().map(|span| Key::char(&span.run, span.off));
            let right_key = right.as_ref().map(|span| Key::char(&span.run, span.off));
            let minted = mint(
                left_key.as_ref(),
                right_key.as_ref(),
                5,
                (Author::device(Who::OWN), other.tie()),
                &mut counter,
                &deployment.field.router,
            )
            .map_err(fault)?;
            let ops = vec![Op::Insert {
                spans: vec![Span {
                    run: minted.run,
                    off: minted.off,
                    len: 5,
                }],
                text: "abcde".to_owned(),
            }];
            if !deployment.check(other, &ops)? {
                return Err(format!("feed {chars}: an honest record refused"));
            }
            deployment.queue(other, counter, ops);
        }
        let folded = deployment.fold()?;
        field
            .jump(folded.router, &folded.chunks, folded.made, None, &[])
            .map_err(held)?;
    }
    if field.render() != deployment.field.text().render() {
        return Err(format!("feed {chars}: the device's view is not the head"));
    }
    Ok(json!({
        "held": "feed",
        "chars": chars,
        "landings": landings,
        "rekeys": deployment.field.rekeys,
        "steps/landing": per(steps(&field) - steps0, landings),
        "compared/landing": per(field.view.compared - compared0, landings),
    }))
}

/// Offline writes, each placed in the middle of the one before (build2.md §7): unsent bytes held
/// while offline, then the row bytes sent on reconnect in calls of 64 records, a fold between
/// calls. `authoring` is the control that mints each write as it is made: its keys deepen a level
/// a write, so the bytes it holds grow with the nest.
fn nest(writes: usize, authoring: bool) -> Out<Value> {
    let mut field = Chars::seed("ab").map_err(held)?;
    let me = writer(1);
    field.tie = me.tie();
    let steps0 = steps(&field);
    let mut at = 1u64;
    for _ in 0..writes {
        field.insert(at, "nest").map_err(held)?;
        if authoring {
            field.mint(usize::MAX, None).map_err(held)?;
        }
        at += 2;
    }
    let held_bytes: usize = field
        .records
        .iter()
        .map(|(counter, record)| {
            if authoring {
                Row {
                    ops: record.row().to_vec(),
                }
                .encode(Row::OWN, Some(me.tie()))
                .map_or_default(|bytes| bytes.len())
            } else {
                field
                    .encode(counter, record)
                    .map_or_default(|bytes| bytes.len())
            }
        })
        .sum();
    let authored_steps = steps(&field) - steps0;
    let mut deployment = Deployment::new("ab", BOUND)?;
    let (mut sent, mut calls, mut deepest) = (0usize, 0usize, 0usize);
    loop {
        field.mint(64, None).map_err(held)?;
        let count = field.size(ROW_BOUND).map_err(held)?;
        let rows = field.send(count);
        if rows.is_empty() {
            break;
        }
        calls += 1;
        for (counter, ops) in rows {
            sent += Row { ops: ops.clone() }
                .encode(Row::OWN, Some(me.tie()))
                .map_err(fault)?
                .len();
            for op in &ops {
                for span in op.spans() {
                    deepest = deepest.max(levels(&span.run));
                }
            }
            if !deployment.check(me, &ops)? {
                return Err(format!("nest {writes}: an honest record refused"));
            }
            deployment.queue(me, counter, ops);
        }
        let folded = deployment.fold()?;
        let records: Vec<(u32, Option<i64>, &[Op])> = folded
            .records
            .iter()
            .map(|(own, _, counter, ops)| (*own, Some(*counter), ops.as_slice()))
            .collect();
        let own = folded.records.first().map(|(own, _, _, _)| *own);
        field
            .apply(&records, folded.made.clone(), folded.router.clone(), own)
            .map_err(held)?;
        for (_, _, counter, _) in &folded.records {
            field.forget(*counter).map_err(held)?;
        }
    }
    if field.render() != deployment.field.text().render() {
        return Err(format!("nest {writes}: the device's view is not the head"));
    }
    Ok(json!({
        "held": if authoring { "nest, minted at authoring (control)" } else { "nest" },
        "writes": writes,
        "unsentBytesHeld": held_bytes,
        "unsentBytes/write": ratio(held_bytes, writes),
        "steps/write": per(authored_steps, writes),
        "calls": calls,
        "rowBytesSent/write": ratio(sent, writes),
        "deepestKeyLevels": deepest,
    }))
}

/// An offline drain of nest writes sent in calls of 500 records with no fold between them
/// (wmint2.md F8, the bound scaled to 64 KiB): sized by row bytes, no row passes the bound;
/// `count` is the control that sizes a call by its records alone.
fn drain(writes: usize, count: bool) -> Out<Value> {
    const SCALED: usize = 64 << 10;
    let mut field = Chars::seed("ab").map_err(held)?;
    let me = writer(1);
    field.tie = me.tie();
    let mut at = 1u64;
    for _ in 0..writes {
        field.insert(at, "nest").map_err(held)?;
        at += 2;
    }
    let (mut calls, mut trimmed, mut largest, mut sent, mut deepest) = (0, 0, 0, 0, 0);
    let mut unfenced = 0usize;
    loop {
        let sweep = field.mint(500, None).map_err(held)?;
        unfenced += usize::from(sweep.base == field.offs);
        let minted = field
            .records
            .values()
            .filter(|record| record.stage.phase() == storage::held::Phase::Minted)
            .count();
        let taken = if count {
            minted.min(500)
        } else {
            field.size(SCALED).map_err(held)?
        };
        if taken < minted.min(500) {
            trimmed += 1;
        }
        let rows = field.send(taken);
        if rows.is_empty() {
            break;
        }
        calls += 1;
        let mut call = 0;
        for (_, ops) in &rows {
            let bytes = Row { ops: ops.clone() }
                .encode(Row::OWN, Some(me.tie()))
                .map_err(fault)?
                .len();
            call += bytes;
            for op in ops {
                for span in op.spans() {
                    deepest = deepest.max(levels(&span.run));
                }
            }
        }
        largest = largest.max(call);
        sent += call;
    }
    Ok(json!({
        "held": if count { "drain, sized by count (control)" } else { "drain" },
        "writes": writes,
        "calls": calls,
        "callsTrimmed": trimmed,
        "largestCall": largest,
        "bound": SCALED,
        "rowBytesSent": sent,
        "deepestKeyLevels": deepest,
        "sweepsUnfenced": unfenced,
    }))
}

pub(super) fn grown(
    red: &mut Vec<String>,
    what: &str,
    small: &Value,
    large: &Value,
    keys: &[&str],
) {
    for key in keys {
        let (few, many) = (super::ratio(small, key), super::ratio(large, key));
        if many.is_nan() || few.is_nan() || many > few.max(1.0) * 3.0 {
            red.push(format!("{what} {key}: {many} at 10x against {few}"));
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the gate's rows in the order they print, each beside its rule"
)]
pub(super) fn run(arguments: &[String]) -> Out<()> {
    match arguments {
        [] => {}
        [command, rest @ ..] if command == "base" => {
            return super::base::run(rest.first().map(String::as_str));
        }
        [command, only @ ..] if command == "kinds" && only.len() <= 1 => {
            let mut red = Vec::new();
            super::heldkinds::run(&mut red, only.first().map(String::as_str));
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held kinds: {}", red.join("; ")))
            };
        }
        [command] if command == "raw" => {
            let mut red = Vec::new();
            super::heldkinds::raw(&mut red);
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held raw: {}", red.join("; ")))
            };
        }
        [command] if command == "crowded" => {
            let mut red = Vec::new();
            super::heldruns::crowded(&mut red)?;
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held crowded: {}", red.join("; ")))
            };
        }
        [command] if command == "runs" => {
            let mut red = Vec::new();
            super::heldruns::run(&mut red)?;
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held runs: {}", red.join("; ")))
            };
        }
        [command, rest @ ..] if command == "session" && rest.len() <= 4 => {
            let mut red = Vec::new();
            let number = |at: usize| -> Out<Option<usize>> {
                rest.get(at)
                    .map(|n| {
                        n.parse()
                            .map_err(|_| "chunk held session [<kind> [<members> [<records> [<seed>]]]]".to_owned())
                    })
                    .transpose()
            };
            super::heldsession::run(
                &mut red,
                rest.first().map(String::as_str).filter(|kind| *kind != "all"),
                number(1)?,
                number(2)?,
                number(3)?,
            );
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held session: {}", red.join("; ")))
            };
        }
        [command, path, rest @ ..]
            if command == "trace" && rest.iter().all(|each| each == "plain") && rest.len() <= 1 =>
        {
            return super::heldtrace::run(path, !rest.is_empty());
        }
        [command] if command == "late" => {
            let mut red = Vec::new();
            super::heldsession::late(&mut red)?;
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held late: {}", red.join("; ")))
            };
        }
        [command] if command == "collide" => {
            let mut red = Vec::new();
            super::heldsession::collide(&mut red)?;
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held collide: {}", red.join("; ")))
            };
        }
        [command] if command == "hot" => {
            let mut red = Vec::new();
            super::heldsession::hotted(&mut red)?;
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held hot: {}", red.join("; ")))
            };
        }
        [command, kind, records] if command == "sends" => {
            let records = records
                .parse()
                .map_err(|_| "chunk held sends [<kind> [<records>]]")?;
            let line = super::heldsession::sends(kind, records)?;
            println!("{line}");
            return if line["diverged"] == serde_json::json!(false)
                && line["entriesApart"] == serde_json::json!(0)
            {
                Ok(())
            } else {
                Err(format!("chunk held sends {kind} {records}: the view is apart from a fold of every record again"))
            };
        }
        [command, rest @ ..] if command == "sends" && rest.len() < 2 => {
            let mut red = Vec::new();
            super::heldsession::sent(rest.first().map(String::as_str), &mut red)?;
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held sends: {}", red.join("; ")))
            };
        }
        [command] if command == "frozen" => {
            let mut red = Vec::new();
            super::heldsession::froze(&mut red)?;
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held frozen: {}", red.join("; ")))
            };
        }
        [command, records, seed] if command == "frozen" => {
            let number = |n: &String| -> Out<usize> {
                n.parse()
                    .map_err(|_| "chunk held frozen <records> <seed chars>".to_owned())
            };
            println!(
                "{}",
                super::heldsession::frozen(number(records)?, number(seed)?)?
            );
            return Ok(());
        }
        [command] if command == "follow" => return follow(),
        [command] if command == "release" => {
            let mut red = Vec::new();
            super::heldsession::released(&mut red)?;
            return if red.is_empty() {
                Ok(())
            } else {
                Err(format!("chunk held release: {}", red.join("; ")))
            };
        }
        [command, seeds, rest @ ..] if command == "contract" => {
            let seeds = seeds
                .parse()
                .map_err(|_| "chunk held contract <seeds> [control]")?;
            return super::replica::run(rest.first().map(String::as_str), seeds);
        }
        _ => {
            return Err(
                "usage: bench-merge merge chunk held [contract <seeds> [ghost|visible|adopt|root|skip] | base [writer|unacked] | kinds [<kind>] | runs | session [<kind> [<members> [<records> [<seed>]]]] | sends [<kind> [<records>]] | frozen [<records> <seed chars>] | follow | release | late | collide | hot | trace <file> [plain]]"
                    .to_owned(),
            )
        }
    }
    let mut red = Vec::new();
    let mut lines = Vec::new();
    for chars in [10_000, 100_000] {
        let (line, mut field) = install(chars)?;
        println!("{line}");
        let view = view(&mut field, 2000)?;
        println!("{view}");
        let rendered = read(&field);
        println!("{rendered}");
        lines.push((line, view, rendered));
    }
    if let [(i1, v1, r1), (i2, v2, r2)] = lines.as_slice() {
        grown(
            &mut red,
            "install",
            i1,
            i2,
            &["compared/segment", "steps/segment"],
        );
        grown(&mut red, "view", v1, v2, &["compared/op", "steps/op"]);
        grown(&mut red, "read", r1, r2, &["steps/char"]);
    }
    let (p1, p2) = (pending(1000)?, pending(10_000)?);
    println!("{p1}\n{p2}");
    grown(
        &mut red,
        "pending",
        &p1,
        &p2,
        &[
            "compared/record",
            "steps/record",
            "mintSteps/record",
            "mintCompared/record",
        ],
    );
    let (x1, x2) = (refused(1000)?, refused(10_000)?);
    println!("{x1}\n{x2}");
    grown(
        &mut red,
        "refused",
        &x1,
        &x2,
        &["steps/refusal", "compared/refusal"],
    );
    let (o1, o2) = (reopen(1000)?, reopen(10_000)?);
    println!("{o1}\n{o2}");
    grown(
        &mut red,
        "reopen",
        &o1,
        &o2,
        &[
            "steps/record",
            "compared/record",
            "storedBytes/record",
            "recordsWritten/record",
            "bytesWritten/record",
        ],
    );
    for line in [&o1, &o2] {
        if line.get("same") != Some(&Value::Bool(true)) {
            red.push("a reopen placed other than the live view held".to_owned());
        }
        if line.get("jumpedWrong") != Some(&json!(0)) {
            red.push("a clean jump moved the view the device wrote".to_owned());
        }
    }
    let (f1, f2) = (feed(10_000)?, feed(100_000)?);
    println!("{f1}\n{f2}");
    grown(
        &mut red,
        "feed",
        &f1,
        &f2,
        &["steps/landing", "compared/landing"],
    );
    let (n1, n2) = (nest(100, false)?, nest(1000, false)?);
    println!("{n1}\n{n2}");
    grown(
        &mut red,
        "nest",
        &n1,
        &n2,
        &["unsentBytes/write", "steps/write", "rowBytesSent/write"],
    );
    let (c1, c2) = (nest(100, true)?, nest(1000, true)?);
    println!("{c1}\n{c2}");
    let mut control = Vec::new();
    grown(
        &mut control,
        "nest control",
        &c1,
        &c2,
        &["unsentBytes/write"],
    );
    if control.is_empty() {
        red.push("the mint-at-authoring control held its nest flat".to_owned());
    }
    super::heldkinds::run(&mut red, None);
    super::heldruns::run(&mut red)?;
    let (d1, d2) = (drain(10_000, false)?, drain(10_000, true)?);
    println!("{d1}\n{d2}");
    if super::ratio(&d1, "largestCall") > super::ratio(&d1, "bound") {
        red.push("a drain call past the row bound".to_owned());
    }
    if super::ratio(&d2, "largestCall") <= super::ratio(&d2, "bound") {
        red.push("the count-sized control stayed within the row bound".to_owned());
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk held: {}", red.join("; ")))
    }
}
