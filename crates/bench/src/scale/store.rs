//! `scale`: the device store's paths the quadratics audit found growing with what the replica
//! held, each run at `n` and `10n` and counted on the allocator (allocations an operation), which
//! no other work on the thread touches. A path is flat when an operation at `10n` takes at most
//! twice the allocations it takes at `n`; one that walked what the replica holds takes ten times.
//! Bytes are not counted: a block the engine decodes on a cache miss is a whole block, and a
//! larger store misses more often, which costs a constant an operation. Each gate prints one
//! `gate` line, which `bench/run.ts --race scale` reads.
//!
//! - `drain` (audit 1): one push window (`batch` of 256 and its `send`) with `n` records pending.
//! - `page` (2): a 32-entry feed page of another writer's entries with `n` records pending.
//! - `pending read` (2): a read with `n` records pending and nothing moved since the last, the
//!   floor under `remote`; its peak is held linear, since each record grows the text it reads.
//! - `remote` (2): an answer page and the field's next read with `n` records pending: another
//!   writer's 32 entries apart from them (`remote apply`), or the device's own oldest record placed
//!   (`own apply`), in allocations; the read's peak is held linear, as `pending read`'s is. The
//!   pages the answer reads and those one more keystroke reads after it are flat (a field opens at
//!   its top), and the read reads no order page (docs/spec/storage/fields/open.md, Tops). The answer's peak is
//!   held flat on a text of 50,000 scalars with 500 and 5,000 pending, and with 500 pending on one
//!   of 500,000 (`answer peak by length`), for it reaches only the rows its entries name.
//! - `feed entry` (2): a keystroke's answer on a text of `n` scalars (100,000 and 1,000,000), in
//!   allocations, bytes allocated, peak bytes and pages read, all flat: an answer reads the pages
//!   its entries name, never the text (docs/spec/storage/fields/open.md, Paths). The keystrokes are spread over
//!   the text, since a view row's size is drawn by its keys' hashes: one place samples one row,
//!   which may hold a few leaves at one length and `BUDGET` bytes at the other. Alone as
//!   `scale feed <dir>`; `scale rich <dir>` runs it on a text with marks (`rich feed entry`), 64
//!   of three keys spread over it and one around each keystroke, which an answer reaches by one
//!   stab of the mark view, never every mark.
//! - `refusal` (3): one record refused with `n` records pending, and on a text `n` long.
//! - `staged` (8, 9): a mutation's write and then its read of one table, once it staged `n` rows
//!   there and read them in that order before: rows it inserted read by position
//!   (`order("desc").first()`), stored rows it patched read by one key (`withIndex` `eq`, `first`).
//! - `page ids` (S9): a 32-row page read in creation order of the rows whose `_id` lies in a bound
//!   holding all `n` of a table's rows, counted in allocations: a page costs the rows it holds,
//!   never the heads the bound admits.
//! - `staged window` (S11): the first 32 of `n` rows a mutation staged, read inside an end key,
//!   counted in allocations: a row costs what it is compared with, not its keys re-encoded.
//! - `nested undo` (S12): `n` nested mutations each patching one row, counted in the bytes the run
//!   holds once they are released: a released call leaves no undo behind.
//! - `count` (S1, S2): a table's rows counted with `n` committed, and in a mutation that staged
//!   as many inserts as it deleted stored rows, counted in the entries stepped onto and the
//!   allocations.
//! - `settle-k` (S8): one push of `n` inserted rows, each then patched by a later push, refused,
//!   counted in allocations: a settlement decodes the queued push and finds each row's image once,
//!   so it costs `n` times what a row costs (held linear, not flat).
//! - `settle-late` (S8e): a feed page landing the Heads of `n` records answered merged, each
//!   archived from the after-image the store kept, counted in allocations beside the same page for
//!   records answered Head, which archive none: the archive costs `n` times what a record costs
//!   (held linear, not flat).
//! - `pull-known` (S4, S10): a settlement answering 16 rows the replica already holds as they are
//!   pulled, each of `n` fields, counted in allocations: a known row is probed, not rendered, so
//!   it is flat in the row.
//! - `pull written` (S10): a settlement answering `n` rows the replica already holds as they are
//!   pulled, counted in the bytes the store's files grow: a known row rewrites no head and leaves
//!   no tombstone of a record it never held, so the settlement writes what its own row costs.
//!   Alone as `scale settles <dir>` with the other settlement gates.
//! - `queued per keystroke` (B1): `k` keystrokes typed offline into a small field of one row
//!   whose document is large, each a replicated mutation the store queues, counted in the bytes
//!   the store holds a keystroke once they are queued: a queued write holds what it changed, so a
//!   keystroke holds well under the document. `outbox per keystroke` counts the same writes in
//!   the outbox's files (docs/spec/storage/outbox.md, Append), at `k` and `10k` keystrokes and at a
//!   document of `d` and `10d` bytes: a call holds what its write changed against its row's base.
//! - `held row` (B4, B8): one page holding `n` rows, its retained result splicing each in, counted
//!   in the bytes the store holds a row once it lands: a row's document, its id mapping and head,
//!   its page membership and its place in the result, so a row costs the same at any `n`.
//! - `pending row` (B7): `n` rows one offline mutation inserted, counted in the bytes the store
//!   holds a row once its push is queued: the row, its pending head and revision and its share of
//!   the push, each state a flag and each digest raw, so a row costs the same at any `n`.
//! - `place` (10): where a pending record writes a field, with `n` records pending.
//! - `fields` (14): one mutation writing `n` fields (each as it holds it, so the record stays
//!   within its command bound), a field's share.
//! - `queue` (7): one scheduled job leased and completed after `n` were, counted in the entries the
//!   engine's scans step onto.
//! - `churn` (B3): `n` scheduled jobs run to the end and past Convex's retention of a finished job,
//!   counted in the bytes the store holds.
//! - `uploads`: the next upload claimed past a walk's place once the walk holds the `n` before it,
//!   as a drain holds those the deployment refused, counted in the entries stepped onto.
//! - `append`: one item appended to a list of `n` as a handler appends it, reading the list whole
//!   and writing it back with the item after it. The write law costs a write by the value it is
//!   handed (docs/spec/fields/cost.yaml, Linear), so its allocations and its peak are held linear,
//!   not flat; the record it authors, what the store persists and the replica sends, is held flat.
//!   `count append` is the same with a count incremented: a value that does not grow, read from the
//!   overlay the store keeps with its `n` records pending, so its read and write and its peak are
//!   flat (docs/spec/storage/fields/cost.md, Reopen).
//! - `backlog`: `n` rows inserted offline, each a text field with its record pending, then one
//!   more. What the store holds once they are written and the peak of the one more are flat: a
//!   field leaves when its operation ends, so memory is what in-flight work reads, never the
//!   backlog (docs/spec/storage/fields/cost.md, Resident). What is held is counted beside the
//!   engine's memtables and block cache, which fill to their budgets whatever the store holds.
//!   Both sizes fold the log at least once: the engine keeps the folded log's file for the next
//!   (docs/spec/storage/maintenance.md, Recycle), an object of its own beside the segment.

use std::path::Path;

use storage::{
    AuthoritativeRow, Bound, Budget, ColValue, ColumnDef, EmbeddedStore, Field, FieldAt,
    FileStoreInput, IndexDef, Membership, Order, Plan, Rejection, RemoteMember, RemotePageWrite,
    RemoteRowTarget, RemoteSettlementOutcome, RemoteSettlementWrite, ResultEntry, ResultRow,
    RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, StorageError, StoreSchema,
    TableDef, TablePlacement, Value,
};
use storage::{
    ScheduledFunctionKind, ScheduledJob, ScheduledState, UploadLeaseWrite, UploadPlace,
    SCHEDULED_JOB_RETENTION_MS,
};
use value::Object;

use crate::fixture::deployment::{Deployment, Intent};
use crate::fixture::device::{schema, Device, FIELD, ROW, TABLE};
use crate::fixture::{catch_up, fresh, Run};
use crate::HEAP;

fn typed(at: usize) -> Intent {
    Intent {
        rank: at,
        text: "k".to_owned(),
        ..Intent::default()
    }
}

/// A device holding a text of `chars` characters the deployment holds too, then `pending`
/// keystrokes authored offline.
fn offline(
    dir: &Path,
    label: &str,
    chars: usize,
    pending: usize,
) -> Result<(Deployment, Device), StorageError> {
    let mut deployment = Deployment::new();
    let mut device = Device::open(&fresh(dir, label))?;
    let mut run = Run::default();
    device.write(Intent {
        text: "a".repeat(chars),
        ..Intent::default()
    })?;
    device.push(&mut deployment, usize::MAX)?;
    catch_up(&mut device, &mut deployment, &mut run, 64)?;
    for at in 0..pending {
        device.write(typed(chars / 2 + at))?;
    }
    Ok((deployment, device))
}

fn drain(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (_, device) = offline(dir, &format!("scale-drain-{n}"), 100, n)?;
    let fields = device.store.fields();
    let (usage, sent) = HEAP.measure(|| -> Result<(), StorageError> {
        let window = fields.batch(0, 256)?;
        let records: Vec<_> = window.iter().map(|held| &held.record).collect();
        fields.send(&records)
    });
    sent?;
    Ok(usage.blocks)
}

fn page(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (mut deployment, device) = offline(dir, &format!("scale-page-{n}"), 100, n)?;
    let mut other = Device::open(&fresh(dir, &format!("scale-page-{n}-other")))?;
    let mut run = Run::default();
    catch_up(&mut other, &mut deployment, &mut run, 64)?;
    for at in 0..32 {
        other.write(typed(at))?;
    }
    other.push(&mut deployment, usize::MAX)?;
    // The store's answer alone: the harness's own bookkeeping after it reads every record.
    let seq = usize::try_from(device.seq()?).unwrap_or(usize::MAX);
    let entries = &deployment.log[seq..(seq + 32).min(deployment.log.len())];
    let heads = std::collections::BTreeMap::new();
    let (usage, fed) = HEAP.measure(|| {
        device
            .store
            .fields()
            .answer(&device.field, entries, &heads, None, None)
    });
    fed?;
    Ok(usage.blocks)
}

/// What a read of a field with `n` records pending costs when nothing moved since the last: the
/// floor under `remote`, whose read opens the same overlay.
fn kept(dir: &Path, n: usize) -> Result<(u64, u64), StorageError> {
    let (_, device) = offline(dir, &format!("scale-kept-{n}"), 100, n)?;
    device.value()?;
    let (usage, read) = HEAP.measure(|| device.value());
    read?;
    Ok((usage.blocks, usage.peak))
}

/// What a remote change costs a field with `n` records pending.
struct Remote {
    /// The answer page and the read after it, in allocations.
    blocks: u64,
    /// The answer page's peak bytes.
    answer: u64,
    /// The read's peak bytes.
    read: u64,
    /// The pages the answer read.
    pages: u64,
    /// The order pages the read read.
    order: u64,
    /// The pages one more keystroke read after them.
    keystroke: u64,
}

/// What a remote change costs a text of `chars` scalars with `n` records pending: an answer page
/// and the read of the field after it, which stands the overlay on the version the page moved to,
/// then one more keystroke. `own` places the device's own oldest record (the deployment's Head
/// moving under the rest); otherwise the page is 32 entries of another writer, apart from where the
/// pending records write.
fn remote(dir: &Path, chars: usize, n: usize, own: bool) -> Result<Remote, StorageError> {
    let label = if own { "own" } else { "other" };
    let (mut deployment, mut device) =
        offline(dir, &format!("scale-remote-{label}-{chars}-{n}"), chars, n)?;
    if own {
        device.push(&mut deployment, 1)?;
    } else {
        let mut other = Device::open(&fresh(dir, &format!("scale-remote-{chars}-{n}-other")))?;
        let mut run = Run::default();
        catch_up(&mut other, &mut deployment, &mut run, 64)?;
        for at in 0..32 {
            other.write(typed(at))?;
        }
        other.push(&mut deployment, usize::MAX)?;
    }
    device.value()?;
    let seq = usize::try_from(device.seq()?).unwrap_or(usize::MAX);
    let entries = &deployment.log[seq..(seq + 32).min(deployment.log.len())];
    let heads: std::collections::BTreeMap<u64, sequence::Own> = entries
        .iter()
        .filter_map(|entry| {
            deployment
                .heads
                .get(&entry.seq)
                .map(|head| (entry.seq, head.clone()))
        })
        .collect();
    let fields = device.store.fields();
    let maintenance = device.store.maintenance();
    let before = maintenance.pages();
    let (answer, answered) =
        HEAP.measure(|| fields.answer(&device.field, entries, &heads, None, None));
    answered?;
    let between = maintenance.pages();
    let (read, value) = HEAP.measure(|| fields.read(&device.field));
    let value = value?;
    let after = maintenance.pages();
    let Value::String(text) = value else {
        return Err(StorageError::Invariant(
            "a text field read no string".to_owned(),
        ));
    };
    let counter = fields.replica()?.next;
    let typed = Value::String(format!("k{text}"));
    let start = maintenance.pages();
    fields.author(counter, &format!("m:{counter}"), &[(device.field, typed)])?;
    let end = maintenance.pages();
    Ok(Remote {
        blocks: answer.blocks + read.blocks,
        answer: answer.peak,
        read: read.peak,
        pages: (between.0 - before.0) + (between.1 - before.1),
        order: after.0 - between.0,
        keystroke: (end.0 - start.0) + (end.1 - start.1),
    })
}

/// What a feed entry costs a text of `chars` scalars: the answers to `KEYS` keystrokes typed one
/// at each `KEYS`th of it, each pushed and answered alone with nothing else pending, in
/// allocations, bytes allocated and the highest peak, and the pages they read.
fn fed(dir: &Path, chars: usize) -> Result<(u64, u64, u64, u64), StorageError> {
    const KEYS: usize = 8;
    const MARKS: usize = 64;
    let spot = |key: usize| chars * (2 * key + 1) / (2 * KEYS);
    let rich = crate::fixture::device::rich();
    let label = if rich {
        "scale-feed-rich"
    } else {
        "scale-feed"
    };
    let (mut deployment, mut device) = offline(dir, &format!("{label}-{chars}"), chars, 0)?;
    let mut run = Run::default();
    if rich {
        let at = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
        let mut marks: Vec<[u32; 4]> = (0..MARKS)
            .map(|nth| [2, at(3 * (nth % 3) + 1), at(nth * (chars / MARKS)), 5])
            .collect();
        marks.extend((0..KEYS).map(|key| [2, 4, at(spot(key) - 4), 16]));
        for params in marks {
            device.write(Intent {
                params,
                ..Intent::default()
            })?;
        }
        device.push(&mut deployment, usize::MAX)?;
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
    }
    let (mut blocks, mut bytes, mut peak, mut pages) = (0, 0, 0, 0);
    for at in 0..KEYS {
        device.write(typed(spot(at)))?;
        device.push(&mut deployment, usize::MAX)?;
        let before = device.store.maintenance().pages();
        let (usage, answered) = HEAP.measure(|| device.feed(&mut deployment, 64));
        answered?;
        let after = device.store.maintenance().pages();
        blocks += usage.blocks;
        bytes += usage.allocated;
        peak = peak.max(usage.peak);
        pages += (after.0 - before.0) + (after.1 - before.1);
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
    }
    Ok((blocks, bytes, peak, pages))
}

/// Gate 2's feed rows: a keystroke's answer on a text that grew tenfold reads the pages its
/// entry names, so its allocations, bytes, peak and pages are flat (docs/spec/storage/fields/open.md, Paths).
pub(super) fn feeds(dir: &Path) -> Result<bool, StorageError> {
    let small = fed(dir, 100_000)?;
    let large = fed(dir, 1_000_000)?;
    let named = |name: &str| {
        if crate::fixture::device::rich() {
            format!("rich {name}")
        } else {
            name.to_owned()
        }
    };
    let mut flat = super::flat(
        2,
        &named("feed entry"),
        "allocations",
        100_000,
        small.0,
        large.0,
    );
    flat &= super::flat(
        2,
        &named("feed entry bytes"),
        "bytes allocated",
        100_000,
        small.1,
        large.1,
    );
    flat &= super::flat(
        2,
        &named("feed entry peak"),
        "peak bytes",
        100_000,
        small.2,
        large.2,
    );
    flat &= super::flat(
        2,
        &named("feed entry pages"),
        "pages read",
        100_000,
        small.3,
        large.3,
    );
    Ok(flat)
}

fn refusal(dir: &Path, chars: usize, n: usize) -> Result<u64, StorageError> {
    let (_, device) = offline(dir, &format!("scale-refusal-{chars}-{n}"), chars, n)?;
    let fields = device.store.fields();
    let window = fields.batch(0, 1)?;
    let Some(first) = window.first() else {
        return Ok(0);
    };
    fields.send(&[&first.record])?;
    let counter = first.record.counter;
    let (usage, settled) = HEAP.measure(|| {
        fields.settle(&sequence::Answer::Rejected {
            counter,
            data: None,
        })
    });
    settled?;
    Ok(usage.blocks)
}

fn place(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (_, device) = offline(dir, &format!("scale-place-{n}"), 100, n)?;
    let fields = device.store.fields();
    let counter = fields.replica()?.next - 1;
    let name = device.field.name.to_vec();
    let (usage, found) = HEAP.measure(|| fields.place(counter, &name));
    found?;
    Ok(usage.blocks)
}

fn written(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let device = Device::open(&fresh(dir, &format!("scale-fields-{n}")))?;
    let kind = &sequence::Kind::Text;
    let rows: Vec<(String, Vec<u8>)> = (0..n)
        .map(|at| {
            (
                format!("notes|r{at}"),
                format!("notes-r{at}-body").into_bytes(),
            )
        })
        .collect();
    let fields: Vec<Field<'_>> = rows
        .iter()
        .map(|(row, name)| Field::new(FieldAt::new("notes", row, "body"), name, kind))
        .collect();
    for field in &fields {
        device.store.fields().create(field)?;
    }
    let values: Vec<(Field<'_>, Value)> = fields
        .iter()
        .map(|field| (*field, Value::String(String::new())))
        .collect();
    let counter = device.store.fields().replica()?.next;
    let (usage, wrote) = HEAP.measure(|| device.store.fields().author(counter, "m", &values));
    wrote?;
    Ok(usage.blocks / u64::try_from(n).unwrap_or(1).max(1))
}

static LIST: std::sync::LazyLock<sequence::Kind> =
    std::sync::LazyLock::new(|| sequence::Kind::List(Box::new(sequence::Kind::Map(Vec::new()))));

/// What `n` appends to a field held pending, then one more, cost: the allocations of the last one's
/// read and write, the bytes of the record it authors, and its peak beside what it grew the
/// engine's buffers by.
struct Appended {
    blocks: u64,
    record: u64,
    peak: u64,
}

static COUNT: sequence::Kind = sequence::Kind::Count;

/// The list's next value: the item `at` after the items it holds.
fn listed(value: &mut Value, at: usize) {
    match value {
        Value::Array(items) => items.push(Value::Object(Object::from([("n", number(at))]))),
        _ => *value = Value::Array(vec![Value::Object(Object::from([("n", number(at))]))]),
    }
}

/// The count's next value: one more.
fn counted(value: &mut Value, _: usize) {
    *value = match value {
        Value::Float64(count) => Value::Float64(*count + 1.0),
        _ => number(1),
    };
}

fn append(
    dir: &Path,
    (label, kind): (&str, &'static sequence::Kind),
    next: fn(&mut Value, usize),
    n: usize,
) -> Result<Appended, StorageError> {
    let device = Device::open(&fresh(dir, &format!("scale-append-{label}-{n}")))?;
    let fields = device.store.fields();
    let field = Field::new(
        FieldAt::new("notes", "notes|list", "items"),
        b"notes-list-items",
        kind,
    );
    fields.create(&field)?;
    let mut counter = fields.replica()?.next;
    let mut append = |at: usize| -> Result<Vec<u8>, StorageError> {
        let mut value = fields.read(&field)?;
        next(&mut value, at);
        let record = fields.author(counter, "m", &[(field, value)])?;
        counter += 1;
        Ok(record.encode())
    };
    for at in 0..n {
        append(at)?;
    }
    let maintenance = device.store.maintenance();
    while maintenance.idle()? {}
    let before = maintenance.held()?;
    let (usage, record) = HEAP.measure(|| append(n));
    let chunk = maintenance.held()?.saturating_sub(before);
    Ok(Appended {
        blocks: usage.blocks,
        record: u64::try_from(record?.len()).unwrap_or(u64::MAX),
        peak: usage.peak.saturating_sub(chunk),
    })
}

/// What `n` rows inserted offline leave held, each a text field of `TYPED` characters with its
/// record pending: the bytes still live once they are written and the engine's maintenance has
/// settled, beside what the engine holds (memtables, block cache, segment tables), and the peak of
/// one more insert beside what that insert grew the engine's buffers by.
struct Backlog {
    resident: u64,
    peak: u64,
}

const TYPED: usize = 64;

fn backlog(dir: &Path, n: usize) -> Result<Backlog, StorageError> {
    let device = Device::open(&fresh(dir, &format!("scale-backlog-{n}")))?;
    let fields = device.store.fields();
    let kind = &sequence::Kind::Text;
    let text = Value::String("k".repeat(TYPED));
    let mut counter = fields.replica()?.next;
    let mut insert = |at: usize| -> Result<(), StorageError> {
        let row = format!("notes|r{at}");
        let name = format!("notes-r{at}-body").into_bytes();
        let field = Field::new(FieldAt::new("notes", &row, "body"), &name, kind);
        fields.create(&field)?;
        fields.author(counter, "m", &[(field, text.clone())])?;
        counter += 1;
        Ok(())
    };
    let maintenance = device.store.maintenance();
    // A merge under way holds the index and filter of the segment it writes; settled, the engine
    // holds only what `held` counts.
    let settle = || -> Result<(), StorageError> {
        while maintenance.idle()? {}
        Ok(())
    };
    settle()?;
    let engine = maintenance.held()?;
    let (written, wrote) = HEAP.measure(|| -> Result<(), StorageError> {
        for at in 0..n {
            insert(at)?;
        }
        settle()
    });
    wrote?;
    let engine = maintenance.held()?.cast_signed() - engine.cast_signed();
    let before = maintenance.held()?;
    let (one, inserted) = HEAP.measure(|| insert(n));
    inserted?;
    let chunk = maintenance.held()?.saturating_sub(before);
    Ok(Backlog {
        resident: (written.live - engine).max(0).cast_unsigned(),
        peak: one.peak.saturating_sub(chunk),
    })
}

const ITEMS: &str = "items";

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

/// What a mutation staged before its write and read.
#[derive(Clone, Copy)]
enum Staged {
    Inserts,
    Patches,
    Window,
}

/// A device table of rows each holding a `rank`, which `by_rank` orders.
fn items() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: ITEMS.to_owned(),
            placement: TablePlacement::Device,
            columns: vec![ColumnDef {
                name: "rank".to_owned(),
                field: Some("rank".to_owned()),
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_rank".to_owned(),
                fields: vec!["rank".to_owned()],
                columns: None,
            }],
            search_indexes: Vec::new(),
        })],
    }
}

fn item(at: usize) -> String {
    crate::fixture::minted(ITEMS, at)
}

fn number(at: usize) -> Value {
    Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX)))
}

fn stage(
    store: &EmbeddedStore,
    write: &RunWrite,
    field: &str,
    at: usize,
) -> Result<(), StorageError> {
    let mut row = Object::new();
    row.insert(field, number(at));
    store
        .run()
        .write(write, ROOM, &Value::Object(row).encode())?;
    Ok(())
}

fn insert(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    let write = RunWrite::Insert {
        table: ITEMS.to_owned(),
        id: item(at),
        root: true,
    };
    stage(store, &write, "rank", at)
}

fn patch(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    let write = RunWrite::Patch {
        table: ITEMS.to_owned(),
        id: item(at),
        unset: Vec::new(),
        time: None,
        root: true,
    };
    stage(store, &write, "value", at)
}

fn start(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    Ok(())
}

/// The mutation's read of one row: the last by position, or the row of one key.
fn read(store: &EmbeddedStore, staged: Staged, n: usize) -> Result<(), StorageError> {
    let (index, bounds, order, fields) = match staged {
        Staged::Inserts => (None, None, Order::Desc, vec!["_creationTime", "_id"]),
        Staged::Window => (None, None, Order::Asc, vec!["_creationTime", "_id"]),
        Staged::Patches => (
            Some("by_rank".to_owned()),
            Some(vec![Bound::Eq {
                value: ColValue::Real(f64::from(u32::try_from(n / 2).unwrap_or(u32::MAX))),
            }]),
            Order::Asc,
            vec!["rank", "_creationTime", "_id"],
        ),
    };
    store.doc().plan().read(&Plan {
        table: ITEMS.to_owned(),
        index,
        bounds,
        order,
        after: None,
        merge: None,
        filters: Vec::new(),
        declared: Vec::new(),
        run: Some(fields.into_iter().map(str::to_owned).collect()),
        take: if let Staged::Window = staged { 32 } else { 1 },
        page: None,
        end: matches!(staged, Staged::Window)
            .then(|| vec![ColValue::Real(f64::MAX), ColValue::Text("~".to_owned())]),
        budget: Budget::default(),
        hosted: 0,
    })?;
    Ok(())
}

fn staged(dir: &Path, staged: Staged, n: usize) -> Result<u64, StorageError> {
    let label = match staged {
        Staged::Inserts => "inserts",
        Staged::Patches => "patches",
        Staged::Window => "window",
    };
    let path = fresh(dir, &format!("scale-staged-{label}-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&items())?;
    if let Staged::Patches = staged {
        start(&store)?;
        for at in 0..n {
            insert(&store, at)?;
        }
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
    }
    start(&store)?;
    let write = |at: usize| match staged {
        Staged::Inserts | Staged::Window => insert(&store, at),
        Staged::Patches => patch(&store, at),
    };
    for at in 0..n {
        write(at)?;
    }
    read(&store, staged, n)?;
    let (usage, ran) = HEAP.measure(|| {
        write(match staged {
            Staged::Inserts | Staged::Window => n,
            Staged::Patches => n / 2,
        })?;
        read(&store, staged, n)
    });
    ran?;
    store.run().finish(RunFinish::Threw)?;
    Ok(usage.blocks)
}

/// A 32-row page of the rows whose `_id` a bound holding all `n` admits.
fn ids(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-ids-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&items())?;
    start(&store)?;
    for at in 0..n {
        insert(&store, at)?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    let plan = Plan {
        table: ITEMS.to_owned(),
        index: None,
        bounds: Some(vec![Bound::Range {
            lower: Some(ColValue::Text(item(0))),
            lower_inclusive: true,
            upper: Some(ColValue::Text(format!("{ITEMS}|~"))),
            upper_inclusive: false,
        }]),
        order: Order::Asc,
        after: None,
        merge: None,
        filters: Vec::new(),
        declared: Vec::new(),
        run: None,
        take: 32,
        page: None,
        end: None,
        budget: Budget::default(),
        hosted: 0,
    };
    let (usage, read) = HEAP.measure(|| store.doc().plan().read(&plan));
    read?;
    Ok(usage.blocks)
}

/// The bytes a run holds after `n` nested mutations each patched one row and were released.
fn nested(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-nested-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&items())?;
    start(&store)?;
    insert(&store, 0)?;
    let (usage, ran) = HEAP.measure(|| -> Result<(), StorageError> {
        for _ in 0..n {
            let mark = store.run().mark()?;
            patch(&store, 0)?;
            store.run().release(mark)?;
        }
        Ok(())
    });
    ran?;
    store.run().finish(RunFinish::Threw)?;
    Ok(u64::try_from(usage.live).unwrap_or_default())
}

const NOTES: &str = "notes";

/// A replicated table of rows, whose pushes the store queues.
fn notes() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}

fn note(at: usize) -> String {
    crate::fixture::minted(NOTES, at)
}

fn hosted(at: usize) -> String {
    format!("{at:032x}")
}

/// The commit sequence of a replicated mutation `mutation` that wrote `rows` rows, inserting them
/// or patching those a push before it inserted.
fn mutate(
    store: &EmbeddedStore,
    mutation: &str,
    rows: usize,
    insert: bool,
) -> Result<i64, StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "notes:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
        }),
    })?;
    for at in 0..rows {
        let (table, id, root) = (NOTES.to_owned(), note(at), true);
        let write = if insert {
            RunWrite::Insert { table, id, root }
        } else {
            RunWrite::Patch {
                table,
                id,
                unset: Vec::new(),
                time: None,
                root,
            }
        };
        stage(store, &write, "text", at)?;
    }
    let finished = store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(finished.commit_seq)
}

fn settle(
    store: &EmbeddedStore,
    mutation: &str,
    commit_seq: i64,
    outcome: RemoteSettlementOutcome,
) -> Result<(), StorageError> {
    store.remote().settlement().write(&RemoteSettlementWrite {
        heads: Vec::new(),
        awaited: Vec::new(),
        mutation_id: mutation.to_owned(),
        expected_commit_seq: commit_seq,
        now_ms: 1,
        outcome,
        record: None,
        observed: None,
    })?;
    Ok(())
}

fn open_notes(dir: &Path, label: &str) -> Result<EmbeddedStore, StorageError> {
    let path = fresh(dir, label);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&notes())?;
    Ok(store)
}

/// The allocations to refuse a push of `n` inserted rows that a later push patched, so each row
/// archives from the refused push's queued after-image.
fn settled(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-settle-k-{n}"))?;
    let seq = mutate(&store, "first", n, true)?;
    mutate(&store, "second", n, false)?;
    let targets = (0..n)
        .map(|at| RemoteRowTarget {
            table: NOTES.to_owned(),
            local_document_id: note(at),
            retain: true,
        })
        .collect();
    let (usage, refused) = HEAP.measure(|| {
        settle(
            &store,
            "first",
            seq,
            RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Rejected,
                schedules: Vec::new(),
                targets,
                projections: Vec::new(),
            },
        )
    });
    refused?;
    Ok(usage.blocks)
}

/// The bytes of the document `queued` types into.
const DOCUMENT: usize = 16 * 1024;

/// A keystroke-sized title: the same length whichever keystroke wrote it.
fn title(at: usize) -> Value {
    Value::String(format!("title {at:026}"))
}

/// A replicated mutation `mutation` writing `row` to the first note: its insert, or a patch.
fn typed_into(
    store: &EmbeddedStore,
    mutation: &str,
    insert: bool,
    row: Object,
) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "notes:type".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
        }),
    })?;
    let (table, id, root) = (NOTES.to_owned(), note(0), true);
    let write = if insert {
        RunWrite::Insert { table, id, root }
    } else {
        RunWrite::Patch {
            table,
            id,
            unset: Vec::new(),
            time: None,
            root,
        }
    };
    store
        .run()
        .write(&write, ROOM, &Value::Object(row).encode())?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn held(store: &EmbeddedStore) -> Result<u64, StorageError> {
    Ok(store
        .maintenance()
        .tally()?
        .iter()
        .map(|(_, _, keys, values)| keys + values)
        .sum())
}

/// The bytes the files beside the store at `path` hold for its outbox, up to the zeros each holds
/// past its last frame (docs/spec/storage/outbox.md, Reserve).
fn outbox(path: &str) -> u64 {
    [0, 1]
        .iter()
        .filter_map(|at| std::fs::read(format!("{path}-outbox-{at}")).ok())
        .map(|bytes| {
            bytes
                .iter()
                .rposition(|&byte| byte != 0)
                .map_or(0, |last| last as u64 + 1)
        })
        .sum()
}

/// The bytes the store, and its outbox, hold for each of `k` keystrokes typed offline into the
/// title of a note whose body is `document` bytes, all queued behind the note's own insert.
fn queued(dir: &Path, k: usize, document: usize) -> Result<(u64, u64), StorageError> {
    let label = format!("scale-queued-{k}-{document}");
    let store = open_notes(dir, &label)?;
    let path = dir
        .join(&label)
        .join("store")
        .to_string_lossy()
        .into_owned();
    let mut row = Object::new();
    row.insert("body", Value::String("a".repeat(document)));
    row.insert("title", title(0));
    typed_into(&store, &format!("{:036}", 0), true, row)?;
    let (before, carried) = (held(&store)?, outbox(&path));
    for at in 1..=k {
        let mut row = Object::new();
        row.insert("title", title(at));
        typed_into(&store, &format!("{at:036}"), false, row)?;
    }
    let k = u64::try_from(k).unwrap_or(u64::MAX);
    Ok((
        held(&store)?.saturating_sub(before) / k,
        outbox(&path).saturating_sub(carried) / k,
    ))
}

/// `queued` at `k` and `10k`, and the outbox's share at `d` and `10d`: flat, and a keystroke
/// holding under a quarter of the document in the store and in the outbox.
fn keystrokes(dir: &Path) -> Result<bool, StorageError> {
    let ((small, carried), (large, carried_large)) =
        (queued(dir, 100, DOCUMENT)?, queued(dir, 1_000, DOCUMENT)?);
    let (_, carried_wide) = queued(dir, 100, 10 * DOCUMENT)?;
    let under = u64::try_from(DOCUMENT / 4).unwrap_or(u64::MAX);
    let mut pass = true;
    for (gate, n, (at, at_m)) in [
        ("queued per keystroke", (100, 1_000), (small, large)),
        (
            "outbox per keystroke",
            (100, 1_000),
            (carried, carried_large),
        ),
        (
            "outbox per keystroke: row size",
            (DOCUMENT as u64, 10 * DOCUMENT as u64),
            (carried, carried_wide),
        ),
    ] {
        let held = at_m <= 2 * at.max(1) && at < under && at_m < under;
        pass &= held;
        println!(
            "{}",
            super::gate(
                "B1",
                gate,
                "bytes held a keystroke",
                n,
                (at, at_m),
                "<= 2x, < d/4",
                held
            )
        );
    }
    Ok(pass)
}

/// `n` pushed mutations, each writing the harness's field of one row, as (mutation id, commit
/// sequence).
fn pushed(device: &Device, n: usize) -> Result<Vec<(String, i64)>, StorageError> {
    (0..n)
        .map(|at| {
            let mutation = format!("late-{at}");
            device.store.run().start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id: mutation.clone(),
                    function: "notes:put".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                }),
            })?;
            let (table, id, root) = (TABLE.to_owned(), ROW.to_owned(), true);
            let write = if at == 0 {
                RunWrite::Insert { table, id, root }
            } else {
                RunWrite::Patch {
                    table,
                    id,
                    unset: Vec::new(),
                    time: None,
                    root,
                }
            };
            let mut row = Object::new();
            row.insert(FIELD, Value::String(format!("{at}")));
            device
                .store
                .run()
                .write(&write, ROOM, &Value::Object(row).encode())?;
            let finished = device.store.run().finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })?;
            Ok((mutation, finished.commit_seq))
        })
        .collect()
}

/// The allocations of the feed page that lands the Heads of `n` records, each sent by its own
/// pushed mutation. Answered merged, the store keeps each record's after-image and the page
/// archives `n` late records; answered Head, nothing is kept and the page archives none.
fn late(dir: &Path, n: usize, merged: bool) -> Result<u64, StorageError> {
    let mut deployment = Deployment::new();
    let mut device = Device::open(&fresh(dir, &format!("scale-late-{merged}-{n}")))?;
    let mut run = Run::default();
    catch_up(&mut device, &mut deployment, &mut run, 64)?;
    let mutations = pushed(&device, n)?;
    device.empty = 1;
    let replica = device.store.fields().replica()?;
    for (held, (mutation, commit_seq)) in device
        .store
        .fields()
        .batch(0, n)?
        .into_iter()
        .zip(&mutations)
    {
        let counter = held.record.counter;
        device.intents.insert(
            counter,
            Intent {
                rank: usize::try_from(counter).unwrap_or(0),
                text: "k".to_owned(),
                empty: true,
                ..Intent::default()
            },
        );
        device.store.fields().send(&[&held.record])?;
        let Some(write) = held.record.fields.first() else {
            continue;
        };
        deployment.push(
            device.writer,
            counter - replica.base,
            (write.base, write.base),
            held.record.clock,
            match &write.edits {
                sequence::Edits::Resolved(edits) => edits,
                sequence::Edits::Positional { .. } => &[],
            },
            &device.intents[&counter],
            true,
        );
        device
            .store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                heads: Vec::new(),
                awaited: Vec::new(),
                mutation_id: mutation.clone(),
                expected_commit_seq: *commit_seq,
                now_ms: 1,
                outcome: RemoteSettlementOutcome::Applied {
                    ids: Vec::new(),
                    dropped: Vec::new(),
                    schedules: Vec::new(),
                    projections: Vec::new(),
                    revisions: std::sync::Arc::from([]),
                    committed_at: None,
                },
                record: Some(if merged {
                    sequence::Answer::Merge { counter }
                } else {
                    sequence::Answer::Head { counter }
                }),
                observed: None,
            })?;
    }
    let seq = usize::try_from(device.seq()?).unwrap_or(usize::MAX);
    let entries = &deployment.log[seq.min(deployment.log.len())..];
    let heads: std::collections::BTreeMap<u64, sequence::Own> = entries
        .iter()
        .filter_map(|entry| {
            deployment
                .heads
                .get(&entry.seq)
                .map(|head| (entry.seq, head.clone()))
        })
        .collect();
    let (usage, fed) = HEAP.measure(|| {
        device
            .store
            .fields()
            .answer(&device.field, entries, &heads, None, None)
    });
    let fed = fed?;
    if let storage::Fed::Applied { archived, .. } = &fed {
        if merged && archived.reroots.len() < n {
            return Err(StorageError::Invariant(format!(
                "late archived {} of {n}",
                archived.reroots.len()
            )));
        }
    }
    Ok(usage.blocks)
}

const KNOWN: usize = 16;

fn pulled(at: usize, fields: usize) -> AuthoritativeRow {
    let mut row = Object::new();
    row.insert("_id", Value::String(hosted(at)));
    row.insert("_creationTime", Value::Float64(1.0));
    for field in 0..fields {
        row.insert(format!("f{field}"), number(field));
    }
    AuthoritativeRow {
        table: NOTES.to_owned(),
        local_document_id: None,
        server_document_id: hosted(at),
        plain_hash: "h".to_owned(),
        row: Some(Value::Object(row)),
        logical_clock: Some(1),
        received_time: 1,
    }
}

/// The allocations of a settlement that answers `KNOWN` rows of `fields` fields as the replica
/// already holds them from a pull.
fn known(dir: &Path, fields: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-pull-known-{fields}"))?;
    let rows = (1..=KNOWN).map(|at| pulled(at, fields)).collect::<Vec<_>>();
    store.remote().page().write(RemotePageWrite {
        subscription: "s".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows.clone(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
    })?;
    let seq = mutate(&store, "only", 1, true)?;
    let (usage, answered) = HEAP.measure(|| {
        settle(
            &store,
            "only",
            seq,
            RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: rows,
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: None,
            },
        )
    });
    answered?;
    Ok(usage.blocks)
}

fn union_field(name: &str) -> (String, Value) {
    let kind = |kind: &str| {
        let mut member = Object::new();
        member.insert("type", Value::String(kind.to_owned()));
        if kind == "id" {
            member.insert("tableName", Value::String(NOTES.to_owned()));
        }
        Value::Object(member)
    };
    let mut union = Object::new();
    union.insert("type", Value::String("union".to_owned()));
    union.insert("value", Value::Array(vec![kind("id"), kind("string")]));
    let mut field = Object::new();
    field.insert("fieldType", Value::Object(union));
    field.insert("optional", Value::Boolean(false));
    (name.to_owned(), Value::Object(field))
}

/// The values a pulled row's `v.union(v.id(notes), v.string())` fields get wrong across `n` rows:
/// any not landing as the deployment wrote it, an id of a row the device does not hold, a string
/// with a hosted id's shape that is no id (one letter no id holds), or a text of the id alphabet
/// whose checksum fails.
fn unions(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-pull-union-{n}"))?;
    let mut schema = notes();
    let fields = ["real", "shaped", "lookalike"].map(union_field);
    let mut document = Object::new();
    for (name, field) in fields {
        document.insert(name, field);
    }
    let mut definition = Object::new();
    definition.insert("type", Value::String("object".to_owned()));
    definition.insert("value", Value::Object(document));
    let mut table = (*schema.tables[0]).clone();
    table.document = Some(storage::json::text(&Value::Object(definition)));
    schema.tables = vec![std::sync::Arc::new(table)];
    store.migration().prepare(&schema)?;
    let shaped = "i".repeat(32);
    let lookalike = "0123456789abcdefghjkmnpqrstvwxyz".to_owned();
    let rows = (1..=n)
        .map(|at| {
            let mut row = Object::new();
            row.insert("_id", Value::String(convex_id(at)));
            row.insert("_creationTime", Value::Float64(1.0));
            row.insert("real", Value::String(convex_id(n + at)));
            row.insert("shaped", Value::String(shaped.clone()));
            row.insert("lookalike", Value::String(lookalike.clone()));
            AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: convex_id(at),
                plain_hash: "h".to_owned(),
                row: Some(Value::Object(row)),
                logical_clock: Some(1),
                received_time: 1,
            }
        })
        .collect::<Vec<_>>();
    store.remote().page().write(RemotePageWrite {
        subscription: "s".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows.clone(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
    })?;
    let mut wrong = 0;
    for (at, row) in (1..).zip(&rows) {
        let Some(local) = value::RowId::decode(&row.server_document_id)
            .map(|id| store.id().local().read(NOTES, id))
            .transpose()?
            .flatten()
        else {
            wrong += 3;
            continue;
        };
        let Some(image) = store.doc().image(NOTES, &local)? else {
            wrong += 3;
            continue;
        };
        let text = |name: &str| match image.get(name) {
            Some(Value::String(held)) => Some(held.as_str()),
            _ => None,
        };
        let real = convex_id(n + at);
        wrong += u64::from(text("real") != Some(real.as_str()));
        wrong += u64::from(text("shaped") != Some(shaped.as_str()));
        wrong += u64::from(text("lookalike") != Some(lookalike.as_str()));
    }
    Ok(wrong)
}

/// The bytes the files of the store at `path` hold: its log, its segments and its outbox.
pub(super) fn files(path: &str) -> u64 {
    std::path::Path::new(path)
        .parent()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|meta| meta.len())
        .sum()
}

/// The bytes the store writes for a settlement answering `n` rows the replica already holds as
/// a pull left them, beside the device's own one written row: a known row is probed, never
/// written again. The answer names no deployment time for them, so the rows a run wrote, which
/// wait for release at that time (docs/spec/sync/pages.yaml, Applied), are not what is counted.
fn rewritten(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let label = format!("scale-pull-written-{n}");
    let store = open_notes(dir, &label)?;
    let path = dir
        .join(&label)
        .join("store")
        .to_string_lossy()
        .into_owned();
    let rows = (1..=n).map(|at| pulled(at, 4)).collect::<Vec<_>>();
    store.remote().page().write(RemotePageWrite {
        subscription: "s".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows.clone(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
    })?;
    let seq = mutate(&store, "only", 1, true)?;
    let answered = rows
        .into_iter()
        .map(|row| AuthoritativeRow {
            logical_clock: None,
            ..row
        })
        .collect();
    let before = files(&path);
    settle(
        &store,
        "only",
        seq,
        RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: answered,
            revisions: std::sync::Arc::from(Vec::new()),
            committed_at: None,
        },
    )?;
    Ok(files(&path).saturating_sub(before))
}

/// A deployment's id for the `at`th row of table number 10001 (convex-backend
/// `crates/value/src/id_v6.rs`): base32 of the table number's varint, sixteen bytes and their
/// Fletcher-16 checksum, so the store packs it as it packs every id a deployment hands it.
pub(super) fn convex_id(at: usize) -> String {
    let digit = |value: u32| {
        let at = usize::try_from(value & 31).unwrap_or(0);
        char::from(
            b"0123456789abcdefghjkmnpqrstvwxyz"
                .get(at)
                .copied()
                .unwrap_or(b'0'),
        )
    };
    let mut bytes = vec![0x91, 0x4e];
    bytes.extend_from_slice(&u128::try_from(at).unwrap_or(u128::MAX).to_be_bytes());
    let (mut low, mut high) = (0u8, 0u8);
    for byte in &bytes {
        low = low.wrapping_add(*byte);
        high = high.wrapping_add(low);
    }
    bytes.extend_from_slice(&[low, high]);
    let mut out = String::new();
    let (mut held, mut bits) = (0u32, 0u32);
    for byte in bytes {
        held = (held << 8 | u32::from(byte)) & 0xFFFF;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(digit(held >> bits));
        }
    }
    if bits > 0 {
        out.push(digit(held << (5 - bits)));
    }
    out
}

pub(super) fn held_row(at: usize) -> storage::Holding {
    storage::Holding {
        member: storage::RemoteMember {
            table: TABLE.to_owned(),
            server_document_id: convex_id(at),
        },
        fields: vec![
            String::from_utf8_lossy(crate::fixture::device::field_at(at).name).into_owned(),
        ],
        lazy: Vec::new(),
        files: Vec::new(),
    }
}

/// The bytes the store holds for each of `n` rows one offline mutation inserted, its push queued:
/// the row, its pending head and revision, its place in the queued push.
fn pending_row(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-pending-row-{n}"))?;
    let before = held(&store)?;
    mutate(&store, "offline", n, true)?;
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    Ok(held(&store)?.saturating_sub(before) / n)
}

/// The bytes the store holds for each of `n` rows one held page lands, its retained result
/// splicing each row in as a paginated query's page does, `disclosed` its collaborative field.
fn holding(dir: &Path, n: usize, disclosed: bool) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-held-row-{n}-{disclosed}"))?;
    let rows = (0..n)
        .map(|at| {
            let mut row = Object::new();
            row.insert("_id", Value::String(convex_id(at)));
            row.insert("_creationTime", Value::Float64(1.0));
            row.insert("title", title(at));
            AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: convex_id(at),
                plain_hash: format!("{at:064x}"),
                row: Some(Value::Object(row)),
                logical_clock: Some(1),
                received_time: 1,
            }
        })
        .collect::<Vec<_>>();
    let members = rows
        .iter()
        .map(|row| RemoteMember {
            table: NOTES.to_owned(),
            server_document_id: row.server_document_id.clone(),
        })
        .collect::<Vec<_>>();
    let mut skeleton = Object::new();
    skeleton.insert("page", Value::Array(vec![Value::Null; n]));
    skeleton.insert("isDone", Value::Boolean(true));
    skeleton.insert("continueCursor", Value::String(String::new()));
    let subscription = format!("page:{}", "d".repeat(64));
    let result = ResultEntry {
        key: "e".repeat(64),
        position: String::new(),
        skeleton: Value::Object(skeleton),
        rows: rows
            .iter()
            .enumerate()
            .map(|(at, row)| ResultRow {
                path: format!("/page/{at}"),
                table: NOTES.to_owned(),
                row_id: row.server_document_id.clone(),
                keys: Vec::new(),
            })
            .collect(),
        fields: Vec::new(),
        page: Some(subscription.clone()),
        skeleton_hash: [0; 32],
    };
    let holdings = if disclosed {
        rows.iter()
            .enumerate()
            .map(|(at, _)| held_row(at))
            .collect()
    } else {
        Vec::new()
    };
    let before = held(&store)?;
    let (usage, written) = HEAP.measure(|| {
        store.remote().page().write(RemotePageWrite {
            subscription,
            members: Membership::Whole(members),
            projections: rows,
            holdings,
            files: Vec::new(),
            received_time: 1,
            results: vec![result],
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
        })
    });
    written?;
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    let bytes = held(&store)?.saturating_sub(before) / n;
    println!(
        "held row{}: {bytes} bytes held, {} bytes allocated, {} peak heap bytes a row",
        if disclosed { " disclosing a field" } else { "" },
        usage.allocated / n,
        usage.peak / n
    );
    Ok(bytes)
}

fn commit(store: &EmbeddedStore, rows: usize) -> Result<(), StorageError> {
    start(store)?;
    for at in 0..rows {
        insert(store, at)?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn wrong(expected: i64, found: i64) -> StorageError {
    StorageError::Invariant(format!("a count of {found}, not {expected}"))
}

/// The entries the engine steps onto and the allocations to count a table of `n` rows, and, with
/// `staged`, the table in a run that inserted `staged` rows and deleted as many stored ones.
fn count(dir: &Path, n: usize, staged: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-count-{n}-{staged}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&items())?;
    commit(&store, n)?;
    if staged > 0 {
        start(&store)?;
        for at in 0..staged {
            insert(&store, n + at)?;
            let write = RunWrite::Delete {
                table: ITEMS.to_owned(),
                id: item(at),
                root: true,
            };
            store.run().write(&write, ROOM, &[])?;
        }
    }
    let before = store.maintenance().steps();
    let (usage, total) = HEAP.measure(|| -> Result<i64, StorageError> {
        let held = store.doc().count().read(ITEMS)?;
        if staged == 0 {
            return Ok(held);
        }
        Ok(held + store.run().delta(ITEMS)?)
    });
    let total = total?;
    let steps = store.maintenance().steps() - before;
    if staged > 0 {
        store.run().finish(RunFinish::Threw)?;
    }
    let expected = i64::try_from(n).unwrap_or(i64::MAX);
    if total != expected {
        return Err(wrong(expected, total));
    }
    Ok(steps + usage.blocks)
}

fn job(at: usize) -> ScheduledJob {
    ScheduledJob {
        job_id: format!("job{at:08}"),
        kind: ScheduledFunctionKind::Mutation,
        name: "local/tick".to_owned(),
        args: Value::Null,
        due_time: 0,
        state: ScheduledState::Pending,
        created_time: i64::try_from(at).unwrap_or(i64::MAX),
        updated_time: 0,
        error: None,
    }
}

/// Leases the next due job and completes it.
fn pop(store: &EmbeddedStore) -> Result<(), StorageError> {
    let schedule = store.schedule();
    if let Some(job) = schedule.lease().write(1, true)? {
        schedule.complete(&job.job_id, 1)?;
    }
    Ok(())
}

/// The entries the engine's scans step onto to lease and complete one job after `n` were, each a
/// delete of its pending entry a scan of the queue from its prefix would step over until a merge
/// drops it; a queue is read from its kept front.
fn queue(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-queue-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&schema())?;
    for at in 0..=n {
        store.schedule().write(&job(at))?;
    }
    for _ in 0..n {
        pop(&store)?;
    }
    let before = store.maintenance().steps();
    pop(&store)?;
    Ok(store.maintenance().steps() - before)
}

/// The bytes the store holds once `n` jobs finished together and their retention ended; the jobs
/// are all there a tick before it ends.
fn churn(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-churn-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&schema())?;
    for at in 0..n {
        store.schedule().write(&job(at))?;
        pop(&store)?;
    }
    store.schedule().expire(SCHEDULED_JOB_RETENTION_MS)?;
    if store.schedule().expiry()?.is_none() {
        return Err(StorageError::Invariant(
            "a finished job expired before its retention ended".to_owned(),
        ));
    }
    store.schedule().expire(SCHEDULED_JOB_RETENTION_MS + 1)?;
    if store.schedule().expiry()?.is_some() {
        return Err(StorageError::Invariant(
            "a finished job outlived its retention".to_owned(),
        ));
    }
    Ok(store
        .maintenance()
        .tally()?
        .iter()
        .map(|(_, _, keys, values)| keys + values)
        .sum())
}

fn upload(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    let stage = store.stage().open()?;
    store
        .stage()
        .append(stage.stage, format!("file {at}").as_bytes())?;
    let time = i64::try_from(at).unwrap_or(i64::MAX);
    store.file().write(
        stage.stage,
        FileStoreInput {
            storage_id: crate::fixture::minted("_storage", at),
            content_type: None,
            source: None,
            sha256: None,
            created_time: time,
            updated_time: time,
        },
    )?;
    Ok(())
}

fn claim(
    store: &EmbeddedStore,
    after: Option<UploadPlace>,
) -> Result<Option<UploadPlace>, StorageError> {
    Ok(store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed {
            now_ms: 1,
            after,
            posting: std::sync::Arc::from([]),
        })?
        .map(|upload| upload.place()))
}

/// The entries the engine's scans step onto to claim the next upload after a walk claimed and
/// holds the `n` before it.
fn uploads(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-uploads-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&schema())?;
    for at in 0..=n {
        upload(&store, at)?;
    }
    let mut after = None;
    for _ in 0..n {
        after = claim(&store, after)?;
    }
    let before = store.maintenance().steps();
    claim(&store, after)?;
    Ok(store.maintenance().steps() - before)
}

/// The `append` gates, at 500 and 5,000 items, and the `backlog` gates, at 25,000 and 250,000 rows.
fn appends(dir: &Path) -> Result<bool, StorageError> {
    let (small, large) = (
        append(dir, ("list", &LIST), listed, 500)?,
        append(dir, ("list", &LIST), listed, 5_000)?,
    );
    let mut flat = super::linear(
        "append",
        "list append",
        "allocations a read and write",
        500,
        small.blocks,
        large.blocks,
    );
    flat &= super::flat(
        "append",
        "list append record",
        "record bytes",
        500,
        small.record,
        large.record,
    );
    flat &= super::linear(
        "append",
        "pending appends peak",
        "peak bytes",
        500,
        small.peak,
        large.peak,
    );
    let (small, large) = (
        append(dir, ("count", &COUNT), counted, 500)?,
        append(dir, ("count", &COUNT), counted, 5_000)?,
    );
    flat &= super::flat(
        "append",
        "count append",
        "allocations a read and write",
        500,
        small.blocks,
        large.blocks,
    );
    flat &= super::flat(
        "append",
        "pending counts peak",
        "peak bytes",
        500,
        small.peak,
        large.peak,
    );
    let (small, large) = (backlog(dir, 25_000)?, backlog(dir, 250_000)?);
    flat &= super::flat(
        "backlog",
        "unsynced inserts resident",
        "bytes held",
        25_000,
        small.resident,
        large.resident,
    );
    flat &= super::flat(
        "backlog",
        "unsynced insert peak",
        "peak bytes",
        25_000,
        small.peak,
        large.peak,
    );
    Ok(flat)
}

/// The scheduled jobs' and uploads' rows.
fn queues(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = super::flat(
        7,
        "queue",
        "entries stepped",
        2_000,
        queue(dir, 2_000)?,
        queue(dir, 20_000)?,
    );
    flat &= super::flat(
        "B3",
        "job churn",
        "bytes held",
        1_000,
        churn(dir, 1_000)?,
        churn(dir, 10_000)?,
    );
    flat &= super::flat(
        7,
        "uploads",
        "entries stepped",
        2_000,
        uploads(dir, 2_000)?,
        uploads(dir, 20_000)?,
    );
    Ok(flat)
}

/// The gates of what the store holds: a keystroke queued offline, and a row a held page lands.
pub(crate) fn bytes(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = keystrokes(dir)?;
    flat &= super::flat(
        "B4",
        "held row",
        "bytes held a row",
        1_000,
        holding(dir, 1_000, false)?,
        holding(dir, 10_000, false)?,
    );
    flat &= super::flat(
        "B4",
        "held row disclosing a field",
        "bytes held a row",
        1_000,
        holding(dir, 1_000, true)?,
        holding(dir, 10_000, true)?,
    );
    flat &= super::flat(
        "B7",
        "pending row",
        "bytes held a row",
        1_000,
        pending_row(dir, 1_000)?,
        pending_row(dir, 10_000)?,
    );
    Ok(flat)
}

/// The settlement gates: a refused push, and an answer of rows the replica already holds.
pub(crate) fn settles(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = true;
    flat &= super::linear(
        "S8",
        "settle-k",
        "allocations a refused push",
        200,
        settled(dir, 200)?,
        settled(dir, 2_000)?,
    );
    flat &= super::linear(
        "S8e",
        "settle-late",
        "allocations a late archive",
        100,
        late(dir, 100, true)?.saturating_sub(late(dir, 100, false)?),
        late(dir, 1_000, true)?.saturating_sub(late(dir, 1_000, false)?),
    );
    flat &= super::flat(
        "S4",
        "pull-known",
        "allocations a known answer",
        100,
        known(dir, 100)?,
        known(dir, 1_000)?,
    );
    flat &= super::none(
        "S13",
        "pull union id",
        "values wrong a pulled row",
        1,
        unions(dir, 1)?,
        unions(dir, 10)?,
    );
    flat &= super::flat(
        "S10",
        "pull written",
        "bytes written a settlement",
        100,
        rewritten(dir, 100)?,
        rewritten(dir, 1_000)?,
    );
    Ok(flat)
}

/// The gates of the plan walk and the run behind it: the staged reads, the `_id` page and the
/// undo log.
fn plans(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = true;
    for (item, shape, name) in [
        (9, Staged::Inserts, "staged inserts"),
        (8, Staged::Patches, "staged patches"),
    ] {
        flat &= super::flat(
            item,
            name,
            "allocations a write and read",
            1_000,
            staged(dir, shape, 1_000)?,
            staged(dir, shape, 10_000)?,
        );
    }
    flat &= super::flat(
        "S11",
        "staged window",
        "allocations a write and read",
        1_000,
        staged(dir, Staged::Window, 1_000)?,
        staged(dir, Staged::Window, 10_000)?,
    );
    flat &= super::flat(
        "S9",
        "page ids",
        "allocations a page",
        1_000,
        ids(dir, 1_000)?,
        ids(dir, 10_000)?,
    );
    flat &= super::flat(
        "S12",
        "nested undo",
        "bytes held",
        1_000,
        nested(dir, 1_000)?,
        nested(dir, 10_000)?,
    );
    Ok(flat)
}

/// Gate 2's text rows: one remote page and one own page applied to a text that grew tenfold.
fn texts(dir: &Path) -> Result<bool, StorageError> {
    let blocks = "allocations";
    let mut flat = true;
    for (own, name) in [(false, "remote apply"), (true, "own apply")] {
        let small = remote(dir, 100, 500, own)?;
        let large = remote(dir, 100, 5_000, own)?;
        flat &= super::flat(2, name, blocks, 500, small.blocks, large.blocks);
        let named = |what: &str| format!("{name} {what}");
        flat &= super::linear(
            2,
            &named("read peak"),
            "peak bytes",
            500,
            small.read,
            large.read,
        );
        flat &= super::flat(
            2,
            &named("pages"),
            "pages read",
            500,
            small.pages,
            large.pages,
        );
        flat &= super::none(
            2,
            &named("read order pages"),
            "order pages read",
            500,
            small.order,
            large.order,
        );
        flat &= super::flat(
            2,
            &named("keystroke pages"),
            "pages read",
            500,
            small.keystroke,
            large.keystroke,
        );
        // On a text of 100 scalars the pending records' own scalars fill the overlay's first view
        // row, which an answer reads and writes whole, until it reaches the row budget near 16,000
        // records (`sequence::v2::store::BUDGET`): a B-tree node filling, not a cost of the count.
        // Held on a text whose rows are full, the peak shows what more records or a longer text
        // cost.
        let full = remote(dir, 50_000, 500, own)?;
        let more = remote(dir, 50_000, 5_000, own)?;
        let long = remote(dir, 500_000, 500, own)?;
        flat &= super::flat(
            2,
            &named("answer peak"),
            "peak bytes",
            500,
            full.answer,
            more.answer,
        );
        flat &= super::flat(
            2,
            &named("answer peak by length"),
            "peak bytes",
            50_000,
            full.answer,
            long.answer,
        );
    }
    Ok(flat)
}

fn drains(dir: &Path) -> Result<bool, StorageError> {
    Ok(super::flat(
        1,
        "drain",
        "allocations",
        1_000,
        drain(dir, 1_000)?,
        drain(dir, 10_000)?,
    ))
}

fn pages(dir: &Path) -> Result<bool, StorageError> {
    Ok(super::flat(
        2,
        "page",
        "allocations",
        500,
        page(dir, 500)?,
        page(dir, 5_000)?,
    ))
}

fn pending(dir: &Path) -> Result<bool, StorageError> {
    let (small, small_peak) = kept(dir, 500)?;
    let (large, large_peak) = kept(dir, 5_000)?;
    let mut flat = super::flat(2, "pending read", "allocations", 500, small, large);
    flat &= super::linear(
        2,
        "pending read peak",
        "peak bytes",
        500,
        small_peak,
        large_peak,
    );
    Ok(flat)
}

fn refusals(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = super::flat(
        3,
        "refusal pending",
        "allocations",
        500,
        refusal(dir, 1_000, 500)?,
        refusal(dir, 1_000, 5_000)?,
    );
    flat &= super::flat(
        3,
        "refusal text",
        "allocations",
        1_000,
        refusal(dir, 1_000, 200)?,
        refusal(dir, 10_000, 200)?,
    );
    Ok(flat)
}

fn counts(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = super::flat(
        "S1",
        "count",
        "entries stepped and allocations",
        1_000,
        count(dir, 1_000, 0)?,
        count(dir, 10_000, 0)?,
    );
    flat &= super::flat(
        "S2",
        "count staged",
        "entries stepped and allocations",
        1_000,
        count(dir, 1_000, 500)?,
        count(dir, 10_000, 5_000)?,
    );
    Ok(flat)
}

fn places(dir: &Path) -> Result<bool, StorageError> {
    Ok(super::flat(
        10,
        "place",
        "allocations",
        1_000,
        place(dir, 1_000)?,
        place(dir, 10_000)?,
    ))
}

fn fields(dir: &Path) -> Result<bool, StorageError> {
    Ok(super::flat(
        14,
        "fields",
        "allocations a field",
        1_000,
        written(dir, 1_000)?,
        written(dir, 10_000)?,
    ))
}

/// A gate group: it prints its gates' lines and answers whether every one held.
type Group<'a> = dyn Fn(&Path) -> Result<bool, StorageError> + 'a;

/// Every gate group `store` runs, in its order; `reverse` runs them last to first, so each one's
/// lines can be shown not to depend on what ran before it in the process.
pub(crate) fn run(dir: &Path, reverse: bool) -> Result<(), StorageError> {
    let composite = |dir: &Path| super::composite::run(dir, reverse);
    let mut groups: [&Group<'_>; 16] = [
        &drains,
        &pages,
        &pending,
        &texts,
        &feeds,
        &refusals,
        &plans,
        &counts,
        &settles,
        &places,
        &fields,
        &queues,
        &bytes,
        &appends,
        &super::parity::run,
        &composite,
    ];
    if reverse {
        groups.reverse();
    }
    let mut flat = true;
    for group in groups {
        flat &= group(dir)?;
    }
    if flat {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "a scale gate is not flat".to_owned(),
        ))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Damage {
    Header,
    Frame,
}

fn put(store: &EmbeddedStore, mutation: &str, at: usize) -> Result<i64, StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "notes:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
        }),
    })?;
    let write = RunWrite::Insert {
        table: NOTES.to_owned(),
        id: note(at),
        root: true,
    };
    stage(store, &write, "text", at)?;
    Ok(store
        .run()
        .finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?
        .commit_seq)
}

fn applied(store: &EmbeddedStore, mutation: &str, seq: i64) -> Result<(), StorageError> {
    settle(
        store,
        mutation,
        seq,
        RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            revisions: std::sync::Arc::from(Vec::new()),
            committed_at: None,
        },
    )
}

#[cold]
#[inline(never)]
fn io(error: &std::io::Error) -> StorageError {
    StorageError::Invariant(error.to_string())
}

fn newer(path: &str) -> Result<(String, Vec<u8>), StorageError> {
    let epoch = |bytes: &[u8]| {
        bytes
            .get(12..20)
            .and_then(|epoch| <[u8; 8]>::try_from(epoch).ok())
            .map_or(0, u64::from_be_bytes)
    };
    let mut files = Vec::new();
    for at in 0..2 {
        let name = format!("{path}-outbox-{at}");
        let bytes = std::fs::read(&name).map_err(|error| io(&error))?;
        files.push((name, bytes));
    }
    files
        .into_iter()
        .max_by_key(|(_, bytes)| epoch(bytes))
        .ok_or_else(|| StorageError::Invariant("the outbox is two files".to_owned()))
}

fn epoch(path: &str) -> Result<u64, StorageError> {
    let (_, bytes) = newer(path)?;
    Ok(bytes
        .get(12..20)
        .and_then(|epoch| <[u8; 8]>::try_from(epoch).ok())
        .map_or(0, u64::from_be_bytes))
}

/// docs/spec/storage/outbox.md, Stale: the held calls an open, and an open emptied first, queue
/// again after `damage` to the newer file, each settled after a compaction left it in the older.
pub(super) fn stale(dir: &Path, held: usize, damage: Damage) -> Result<(u64, u64), StorageError> {
    let label = match damage {
        Damage::Header => "header",
        Damage::Frame => "frame",
    };
    let path = fresh(dir, &format!("scale-stale-{label}-{held}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&notes())?;
    store.outbox().carried()?;
    let mut seqs = Vec::with_capacity(held);
    for at in 0..held {
        seqs.push(put(&store, &format!("held{at}"), at)?);
    }
    let first = epoch(&path)?;
    let mut at = held;
    while epoch(&path)? == first {
        let mutation = format!("trip{at}");
        let seq = put(&store, &mutation, at)?;
        applied(&store, &mutation, seq)?;
        at += 1;
    }
    for _ in 0..8 {
        let mutation = format!("trip{at}");
        let seq = put(&store, &mutation, at)?;
        applied(&store, &mutation, seq)?;
        at += 1;
    }
    for (at, seq) in seqs.into_iter().enumerate() {
        applied(&store, &format!("held{at}"), seq)?;
    }
    store.wal().fence_write()?;
    store.close()?;
    drop(store);
    let (name, mut bytes) = newer(&path)?;
    let at = match damage {
        Damage::Header => vec![0, storage::COPY],
        Damage::Frame => {
            let region = bytes
                .get(20..28)
                .and_then(|region| <[u8; 8]>::try_from(region).ok())
                .map_or(0, u64::from_be_bytes);
            vec![usize::try_from(storage::FRAMES as u64 + region + 8).unwrap_or(usize::MAX)]
        }
    };
    for at in at {
        let byte = bytes.get_mut(at).ok_or_else(|| {
            StorageError::Invariant("the probe's damage lies past the file".to_owned())
        })?;
        *byte ^= 0xff;
    }
    std::fs::write(&name, &bytes).map_err(|error| io(&error))?;
    let copy = fresh(dir, &format!("scale-stale-{label}-{held}-emptied"));
    for entry in
        std::fs::read_dir(Path::new(&path).parent().unwrap_or(dir)).map_err(|error| io(&error))?
    {
        let entry = entry.map_err(|error| io(&error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix("store") {
            std::fs::copy(entry.path(), format!("{copy}{rest}")).map_err(|error| io(&error))?;
        }
    }
    let replayed = |store: EmbeddedStore| -> Result<u64, StorageError> {
        let carried = store.outbox().carry()?;
        store.close()?;
        Ok(carried
            .iter()
            .filter(|call| call.id.starts_with("held"))
            .count() as u64)
    };
    let intact = replayed(EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        inputs.now,
    )?)?;
    let emptied = replayed(EmbeddedStore::open_emptied(
        &copy,
        "selector",
        "identity",
        inputs.entropy,
        inputs.now,
    )?)?;
    Ok((intact, emptied))
}

pub(super) fn image(path: &str, copy: &str) -> Result<(), StorageError> {
    let parent = Path::new(path)
        .parent()
        .ok_or_else(|| StorageError::Invariant("the probe's store has no folder".to_owned()))?;
    for entry in std::fs::read_dir(parent).map_err(|error| io(&error))? {
        let entry = entry.map_err(|error| io(&error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix("store") {
            std::fs::copy(entry.path(), format!("{copy}{rest}")).map_err(|error| io(&error))?;
        }
    }
    Ok(())
}

fn requeued(store: &EmbeddedStore) -> Result<u64, StorageError> {
    let carried = store.outbox().carry()?;
    store.close()?;
    Ok(carried
        .iter()
        .filter(|call| call.id.starts_with("held"))
        .count() as u64)
}

fn unanswered(
    dir: &Path,
    name: &str,
    held: usize,
) -> Result<(String, EmbeddedStore, Vec<i64>), StorageError> {
    let path = fresh(dir, name);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&notes())?;
    store.outbox().carried()?;
    let seqs = (0..held)
        .map(|at| put(&store, &format!("held{at}"), at))
        .collect::<Result<_, _>>()?;
    Ok((path, store, seqs))
}

fn reopen(path: &str, emptied: bool) -> Result<EmbeddedStore, StorageError> {
    let inputs = crate::fixture::inputs::Inputs::open(path)?;
    if emptied {
        EmbeddedStore::open_emptied(path, "selector", "identity", inputs.entropy, inputs.now)
    } else {
        EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)
    }
}

fn local() -> StoreSchema {
    let mut schema = notes();
    schema.hash = "1".repeat(64);
    schema.tables = vec![std::sync::Arc::new(TableDef {
        name: NOTES.to_owned(),
        placement: TablePlacement::Device,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
    })];
    schema
}

/// docs/spec/storage/outbox.md, Stale: the applied calls a reopen queues again after a power cut
/// kept their NORMAL settlements and the outbox only as the fence before them left it.
pub(super) fn unsettled(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, seqs) = unanswered(dir, &format!("scale-unsettled-{held}"), held)?;
    store.wal().fence_write()?;
    let fenced = (0..2)
        .map(|at| std::fs::read(format!("{path}-outbox-{at}")).map_err(|error| io(&error)))
        .collect::<Result<Vec<_>, _>>()?;
    for (at, seq) in seqs.into_iter().enumerate() {
        applied(&store, &format!("held{at}"), seq)?;
    }
    let copy = fresh(dir, &format!("scale-unsettled-{held}-cut"));
    image(&path, &copy)?;
    for (at, bytes) in fenced.iter().enumerate() {
        std::fs::write(format!("{copy}-outbox-{at}"), bytes).map_err(|error| io(&error))?;
    }
    store.close()?;
    requeued(&reopen(&copy, false)?)
}

pub(super) fn stranded(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-stranded-{held}"), held)?;
    store.close()?;
    drop(store);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store =
        EmbeddedStore::open_emptied(&path, "selector", "other", inputs.entropy, inputs.now)?;
    store.migration().prepare(&notes())?;
    let seq = put(&store, "mine", held)?;
    store.wal().fence_write()?;
    let fenced = outboxes(&path)?;
    applied(&store, "mine", seq)?;
    let copy = fresh(dir, &format!("scale-stranded-{held}-cut"));
    image(&path, &copy)?;
    for (at, bytes) in fenced.iter().enumerate() {
        std::fs::write(format!("{copy}-outbox-{at}"), bytes).map_err(|error| io(&error))?;
    }
    store.close()?;
    drop(store);
    requeued(&reopen(&copy, false)?)
}

/// docs/spec/storage/outbox.md, Stale
pub(super) fn uncarried(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-uncarried-{held}"), held)?;
    store.close()?;
    drop(store);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store =
        EmbeddedStore::open_emptied(&path, "selector", "other", inputs.entropy, inputs.now)?;
    store.migration().prepare(&notes())?;
    store.outbox().carried()?;
    let fenced = outboxes(&path)?;
    let seq = put(&store, "mine", held)?;
    applied(&store, "mine", seq)?;
    store.identity().write("identity", None)?;
    store.wal().fence_write()?;
    let copy = fresh(dir, &format!("scale-uncarried-{held}-cut"));
    image(&path, &copy)?;
    for (at, bytes) in fenced.iter().enumerate() {
        std::fs::write(format!("{copy}-outbox-{at}"), bytes).map_err(|error| io(&error))?;
    }
    store.close()?;
    drop(store);
    requeued(&reopen(&copy, false)?)
}

pub(super) struct Failing {
    pub(super) runs: u64,
    pub(super) failed: u64,
    pub(super) codes: u64,
    pub(super) calls: u64,
    pub(super) rows: u64,
    pub(super) twice: u64,
}

fn carrying(store: &EmbeddedStore, held: usize) -> Result<usize, StorageError> {
    for (at, call) in store.outbox().carry()?.into_iter().enumerate() {
        let inserts = call
            .inserts
            .iter()
            .map(|(table, _)| crate::fixture::minted(table, held + at))
            .collect();
        store.outbox().replay(storage::Replayed {
            id: call.id,
            id_paths: Vec::new(),
            inserts,
            schema_hash: "1".repeat(64),
            module_graph_hash: "0".repeat(64),
        })?;
    }
    store.outbox().carried()?;
    store.outbox().restore().map(|restored| restored.written)
}

pub(super) fn carry_failing(dir: &Path, held: usize) -> Result<Failing, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-carrying-{held}"), held)?;
    for at in 0..held {
        put(&store, &format!("live{at}"), held + at)?;
    }
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let reset = fresh(dir, &format!("scale-carrying-{held}-reset"));
    image(&path, &reset)?;
    let store = reopen(&reset, true)?;
    store.close()?;
    drop(store);
    let mut tally = Failing {
        runs: 0,
        failed: 0,
        codes: 0,
        calls: 0,
        rows: 0,
        twice: 0,
    };
    for after in 0.. {
        let copy = fresh(dir, &format!("scale-carrying-{held}-cut"));
        image(&reset, &copy)?;
        let store = reopen(&copy, false)?;
        store.migration().prepare(&keeping())?;
        storage::FILES.fail_after(Some(after));
        let carried = carrying(&store, held);
        storage::FILES.fail_after(None);
        tally.runs += 1;
        let failed = match carried {
            Ok(_) => false,
            Err(error) => {
                tally.failed += 1;
                tally.codes += u64::from(!matches!(
                    error.code(),
                    "EMBEDDED_STORAGE" | "EMBEDDED_STORE_ENDED" | "EMBEDDED_COMMIT_INDETERMINATE"
                ));
                true
            }
        };
        store.close().ok();
        drop(store);
        let store = reopen(&copy, false)?;
        store.migration().prepare(&keeping())?;
        carrying(&store, held)?;
        let queued = store.remote().pending().queued()?.count as u64;
        let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or(u64::MAX);
        tally.calls += store.outbox().carry()?.len() as u64 + (held as u64).saturating_sub(queued);
        tally.rows += (held as u64).saturating_sub(rows);
        tally.twice += rows.saturating_sub(held as u64) + queued.saturating_sub(held as u64);
        store.close()?;
        if !failed {
            break;
        }
    }
    Ok(tally)
}

/// docs/spec/sync/auth/partitions.yaml, Partition: the unsent writes a carry queues after a clear.
pub(super) fn cleared(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (_, store, _) = unanswered(dir, &format!("scale-cleared-{held}"), held)?;
    store.identity().clear()?;
    requeued(&store)
}

fn outboxes(path: &str) -> Result<Vec<Vec<u8>>, StorageError> {
    (0..2)
        .map(|at| std::fs::read(format!("{path}-outbox-{at}")).map_err(|error| io(&error)))
        .collect()
}

fn outbox_ordered() -> u64 {
    let outbox = storage::FILES.read()[lsm::counted::Class::Outbox as usize];
    outbox.syncs + outbox.orders
}

/// docs/spec/storage/outbox.md, Stale: the unsent writes queued after a power cut kept the log
/// through a clear before its carry, and the outbox only as its last order left it.
pub(super) fn wiped(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-wiped-{held}"), held)?;
    let seq = put(&store, "done", held)?;
    store.wal().fence_write()?;
    let mut kept = outboxes(&path)?;
    applied(&store, "done", seq)?;
    let ordered = outbox_ordered();
    store.identity().clear()?;
    if outbox_ordered() > ordered {
        kept = outboxes(&path)?;
    }
    let copy = fresh(dir, &format!("scale-wiped-{held}-cut"));
    image(&path, &copy)?;
    for (at, bytes) in kept.iter().enumerate() {
        std::fs::write(format!("{copy}-outbox-{at}"), bytes).map_err(|error| io(&error))?;
    }
    store.close()?;
    requeued(&reopen(&copy, false)?)
}

/// docs/spec/storage/outbox.md, Validator: the replays refused once notes are no longer replicated.
pub(super) fn unplaced(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-unplaced-{held}"), held)?;
    store.close()?;
    let store = reopen(&path, true)?;
    store.migration().prepare(&local())?;
    let mut refused = 0;
    for (at, call) in store.outbox().carry()?.into_iter().enumerate() {
        let inserts = call
            .inserts
            .iter()
            .map(|(table, _)| crate::fixture::minted(table, held + at))
            .collect();
        let replayed = store.outbox().replay(storage::Replayed {
            id: call.id,
            id_paths: Vec::new(),
            inserts,
            schema_hash: "1".repeat(64),
            module_graph_hash: "0".repeat(64),
        });
        refused += u64::from(replayed.is_err());
    }
    store.close()?;
    Ok(refused)
}

/// docs/spec/storage/migration.md, Policy: the cut calls queued again by an emptied store after
/// the migration failed past its policy, after it cut over, and by a copy then emptied.
pub(super) fn cut(dir: &Path, held: usize) -> Result<(u64, u64, u64), StorageError> {
    let target = storage::Target::new(local())?;
    let policy = |store: &EmbeddedStore| -> Result<i64, StorageError> {
        let candidate = store.migration().prepare(&local())?;
        let generation = candidate.candidate_generation;
        while !store.migration().copy().step(generation)?.done {}
        while !store.migration().policy().step(&target, generation)?.done {}
        Ok(generation)
    };
    let (path, store, _) = unanswered(dir, &format!("scale-cut-{held}"), held)?;
    policy(&store)?;
    store.close()?;
    let failed = requeued(&reopen(&path, true)?)?;
    let (path, store, _) = unanswered(dir, &format!("scale-cutover-{held}"), held)?;
    let generation = policy(&store)?;
    let migration = store.migration();
    let schema = local();
    migration.finalize(&schema, generation)?;
    migration.bind(&schema, generation)?;
    while !migration.materialize().step(generation)?.done {}
    let mut at = storage::Check::default();
    while !migration.check(&target, generation, &mut at)?.done {}
    migration.unbind()?;
    migration.cutover(&schema, generation)?;
    let replayed = requeued(&store)?;
    let copy = fresh(dir, &format!("scale-cutover-{held}-emptied"));
    image(&path, &copy)?;
    let emptied = requeued(&reopen(&copy, true)?)?;
    Ok((failed, replayed, emptied))
}

/// docs/spec/storage/outbox.md, Incompatible: whether a later version's outbox refused the open,
/// and the writes a carry queues once it is put back, each one the refusal emptied from the store.
pub(super) fn foreign(dir: &Path, held: usize) -> Result<(bool, u64), StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-foreign-{held}"), held)?;
    store.close()?;
    drop(store);
    let (name, bytes) = newer(&path)?;
    let mut later = bytes.clone();
    later[8] = 7;
    let sum = lsm::checksum(&later[..32]).to_be_bytes();
    later[32..36].copy_from_slice(&sum);
    std::fs::write(&name, &later).map_err(|error| io(&error))?;
    let refused = reopen(&path, false)
        .err()
        .is_some_and(|error| error.code() == "EMBEDDED_STORE_INCOMPATIBLE");
    std::fs::write(&name, &bytes).map_err(|error| io(&error))?;
    Ok((refused, requeued(&reopen(&path, false)?)?))
}

const DRAFTS: &str = "drafts";
const REVISIONS: &str = "__e_revisions";

fn plain(name: &str, placement: TablePlacement) -> std::sync::Arc<TableDef> {
    std::sync::Arc::new(TableDef {
        name: name.to_owned(),
        placement,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
    })
}

fn keeping() -> StoreSchema {
    let mut schema = notes();
    schema.tables.push(plain(DRAFTS, TablePlacement::Device));
    schema.tables.push(std::sync::Arc::new(TableDef {
        name: REVISIONS.to_owned(),
        placement: TablePlacement::Replicated,
        columns: vec![ColumnDef {
            name: "revId".to_owned(),
            field: Some("revId".to_owned()),
        }],
        merge_fields: Vec::new(),
        document: None,
        indexes: vec![IndexDef {
            name: "by_revid".to_owned(),
            fields: vec!["revId".to_owned()],
            columns: None,
        }],
        search_indexes: Vec::new(),
    }));
    schema
}

fn retyped() -> StoreSchema {
    let mut schema = keeping();
    schema.hash = "2".repeat(64);
    let rank = Value::Object(Object::from([
        (
            "fieldType".to_owned(),
            Value::Object(Object::from([(
                "type".to_owned(),
                Value::String("string".to_owned()),
            )])),
        ),
        ("optional".to_owned(), Value::Boolean(false)),
    ]));
    let document = Value::Object(Object::from([
        ("type".to_owned(), Value::String("object".to_owned())),
        (
            "value".to_owned(),
            Value::Object(Object::from([("rank".to_owned(), rank)])),
        ),
    ]));
    let mut drafts = (*plain(DRAFTS, TablePlacement::Device)).clone();
    drafts.document = Some(storage::json::text(&document));
    schema.tables[1] = std::sync::Arc::new(drafts);
    schema
}

pub(super) const KEPT_FILE: u64 = (1 << 20) + 4096;

fn kept_bytes(at: usize) -> Vec<u8> {
    let size = if at == 0 {
        usize::try_from(KEPT_FILE).unwrap_or(0)
    } else {
        512
    };
    format!("file {at} ").bytes().cycle().take(size).collect()
}

pub(super) struct Emptied {
    pub(super) rows: u64,
    pub(super) revisions: u64,
    pub(super) files: u64,
    pub(super) bytes: u64,
    pub(super) kept: u64,
    pub(super) keep: Carry,
    pub(super) restored: u64,
    pub(super) restore: Carry,
    pub(super) again: u64,
    pub(super) ahead: u64,
    pub(super) opened: u64,
}

pub(super) struct Carry {
    pub(super) written: [lsm::counted::Tally; 5],
    pub(super) blocks: u64,
    pub(super) peak: u64,
}

fn restoring(store: &EmbeddedStore) -> Result<usize, StorageError> {
    store.outbox().restore().map(|restored| restored.written)
}

fn counted_carry(
    work: impl FnOnce() -> Result<usize, StorageError>,
) -> Result<(u64, Carry), StorageError> {
    let before = storage::FILES.read();
    let (usage, done) = HEAP.measure(work);
    let after = storage::FILES.read();
    let written = std::array::from_fn(|class| after[class].since(before[class]));
    Ok((
        done? as u64,
        Carry {
            written,
            blocks: usage.blocks,
            peak: usage.peak,
        },
    ))
}

fn keeper(
    dir: &Path,
    name: &str,
    held: usize,
) -> Result<(String, EmbeddedStore, Vec<String>), StorageError> {
    let path = fresh(dir, name);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&keeping())?;
    start(&store)?;
    for at in 0..held {
        let write = RunWrite::Insert {
            table: DRAFTS.to_owned(),
            id: crate::fixture::minted(DRAFTS, at),
            root: true,
        };
        stage(&store, &write, "rank", at)?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    let seq = mutate(&store, "refused", held, true)?;
    let targets = (0..held)
        .map(|at| RemoteRowTarget {
            table: NOTES.to_owned(),
            local_document_id: note(at),
            retain: true,
        })
        .collect();
    settle(
        &store,
        "refused",
        seq,
        RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Rejected,
            schedules: Vec::new(),
            targets,
            projections: Vec::new(),
        },
    )?;
    let mut digests = Vec::with_capacity(held);
    for at in 0..held {
        let stage = store.stage().open()?;
        store.stage().append(stage.stage, &kept_bytes(at))?;
        let time = i64::try_from(at).unwrap_or(i64::MAX);
        let metadata = store.file().write(
            stage.stage,
            FileStoreInput {
                storage_id: crate::fixture::minted("_storage", at),
                content_type: Some("text/plain".to_owned()),
                source: None,
                sha256: None,
                created_time: time,
                updated_time: time,
            },
        )?;
        digests.push(metadata.sha256);
    }
    Ok((path, store, digests))
}

fn outbox_fetched() -> u64 {
    storage::FILES.read()[lsm::counted::Class::Outbox as usize].fetched
}

/// docs/spec/storage/outbox.md, Kept, Restored
pub(super) fn emptied(dir: &Path, held: usize) -> Result<Emptied, StorageError> {
    let (path, store, digests) = keeper(dir, &format!("scale-kept-{held}"), held)?;
    let (kept, keep) = counted_carry(|| store.outbox().keep())?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    let ahead = storage::AHEAD.load(std::sync::atomic::Ordering::Relaxed);
    let (restored, restore) = counted_carry(|| restoring(&store))?;
    let ahead = storage::AHEAD.load(std::sync::atomic::Ordering::Relaxed) - ahead;
    let again = restoring(&store)? as u64;
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    let revisions = u64::try_from(store.doc().count().read(REVISIONS)?).unwrap_or_default();
    let mut files = 0;
    let mut bytes = 0;
    for (at, digest) in digests.iter().enumerate() {
        let id = crate::fixture::minted("_storage", at);
        let held = store.upload().read(&id)?.is_some();
        let same = store
            .file()
            .read(&id)?
            .is_some_and(|metadata| metadata.sha256 == *digest);
        files += u64::from(held);
        bytes += u64::from(held && same);
    }
    store.close()?;
    drop(store);
    let before = outbox_fetched();
    let store = reopen(&path, false)?;
    let opened = outbox_fetched() - before;
    store.close()?;
    Ok(Emptied {
        rows,
        revisions,
        files,
        bytes,
        kept,
        keep,
        restored,
        restore,
        again,
        ahead,
        opened,
    })
}

/// docs/spec/storage/outbox.md, Kept
pub(super) fn unkept(dir: &Path, held: usize) -> Result<(bool, u64), StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-unkept-{held}"), held)?;
    storage::FILES.fill(64 * 1024);
    let failed = store.outbox().keep().is_err();
    storage::FILES.fill(0);
    start(&store)?;
    for at in 0..held {
        let write = RunWrite::Delete {
            table: DRAFTS.to_owned(),
            id: crate::fixture::minted(DRAFTS, at),
            root: true,
        };
        store.run().write(&write, ROOM, &[])?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    store.close()?;
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore()?;
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok((failed, rows))
}

/// docs/spec/storage/outbox.md, Kept, Restored: one file of `size` bytes awaiting upload, kept
/// and then restored, each counted; and whether it came back whole.
pub(super) fn filed(dir: &Path, size: usize) -> Result<(Carry, Carry, bool), StorageError> {
    let path = fresh(dir, &format!("scale-filed-{size}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&keeping())?;
    let stage = store.stage().open()?;
    let piece: Vec<u8> = b"a filed file "
        .iter()
        .copied()
        .cycle()
        .take(64 * 1024)
        .collect();
    let mut left = size;
    while left > 0 {
        let take = left.min(piece.len());
        store.stage().append(stage.stage, &piece[..take])?;
        left -= take;
    }
    let id = crate::fixture::minted("_storage", 0);
    let metadata = store.file().write(
        stage.stage,
        FileStoreInput {
            storage_id: id.clone(),
            content_type: Some("text/plain".to_owned()),
            source: None,
            sha256: None,
            created_time: 0,
            updated_time: 0,
        },
    )?;
    let (_, keep) = counted_carry(|| store.outbox().keep())?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    let (_, restore) = counted_carry(|| restoring(&store))?;
    let whole = store
        .file()
        .read(&id)?
        .is_some_and(|held| held.sha256 == metadata.sha256);
    store.close()?;
    Ok((keep, restore, whole))
}

/// docs/spec/storage/outbox.md, Kept: the outbox bytes an open and its restore read in a
/// partition other than the one whose `held` rows, revisions and files are kept.
pub(super) fn elsewhere(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-elsewhere-{held}"), held)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store =
        EmbeddedStore::open_emptied(&path, "selector", "other", inputs.entropy, inputs.now)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore()?;
    store.close()?;
    drop(store);
    let before = outbox_fetched();
    let store = EmbeddedStore::open(&path, "selector", "other", inputs.entropy, inputs.now)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore()?;
    let read = outbox_fetched() - before;
    store.close()?;
    Ok(read)
}

fn body(size: usize) -> Value {
    Value::String("x".repeat(size))
}

fn drafted(
    store: &EmbeddedStore,
    held: usize,
    insert: bool,
    rank: usize,
    fill: usize,
) -> Result<(), StorageError> {
    start(store)?;
    for at in 0..held {
        let id = crate::fixture::minted(DRAFTS, at);
        let write = if insert {
            RunWrite::Insert {
                table: DRAFTS.to_owned(),
                id,
                root: true,
            }
        } else {
            RunWrite::Patch {
                table: DRAFTS.to_owned(),
                id,
                unset: Vec::new(),
                time: None,
                root: true,
            }
        };
        let mut row = Object::new();
        row.insert("rank", number(rank));
        row.insert("body", body(fill));
        store
            .run()
            .write(&write, ROOM, &Value::Object(row).encode())?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn older(store: &EmbeddedStore, held: usize) -> Result<u64, StorageError> {
    let mut older = 0;
    for at in 0..held {
        let Some(image) = store
            .doc()
            .image(DRAFTS, &crate::fixture::minted(DRAFTS, at))?
        else {
            continue;
        };
        if let Value::Object(fields) = &image {
            older += u64::from(fields.get("rank") == Some(&number(1)));
        }
    }
    Ok(older)
}

pub(super) fn doubled(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-doubled-{held}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&keeping())?;
    drafted(&store, held, true, 1, storage::STEP)?;
    store.outbox().keep()?;
    drafted(&store, held, false, 2, storage::STEP)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore()?;
    let older = older(&store, held)?;
    store.close()?;
    Ok(older)
}

/// docs/spec/storage/outbox.md, Restored
pub(super) fn doubled_full(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-doubled-full-{held}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&keeping())?;
    drafted(&store, held, true, 1, storage::STEP)?;
    store.outbox().keep()?;
    drafted(&store, held, false, 2, 2 * storage::STEP)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    storage::FILES.fill(3 * storage::STEP as u64 / 2);
    let failed = store.outbox().restore().is_err();
    storage::FILES.fill(0);
    store.outbox().restore()?;
    let left = older(&store, held)?;
    store.close()?;
    if !failed {
        return Err(StorageError::Invariant(
            "the probe's restore did not fail between its copies".to_owned(),
        ));
    }
    Ok(left)
}

fn rot(path: &str, frame: usize, length: bool) -> Result<(), StorageError> {
    for name in [
        format!("{path}-outbox-kept-0"),
        format!("{path}-outbox-kept-1"),
    ] {
        let Ok(mut bytes) = std::fs::read(&name) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let mut at = 0;
        for _ in 0..frame {
            let head: [u8; 4] = bytes[at..at + 4]
                .try_into()
                .map_err(|_| StorageError::Invariant("the probe's frame is short".to_owned()))?;
            at += 8 + u32::from_be_bytes(head) as usize;
        }
        bytes[if length { at } else { at + 16 }] ^= 0x40;
        std::fs::write(&name, bytes).map_err(|error| io(&error))?;
        return Ok(());
    }
    Err(StorageError::Invariant(
        "the probe's store kept nothing".to_owned(),
    ))
}

pub(super) struct Rotted {
    pub(super) refused: u64,
    pub(super) written: u64,
    pub(super) damaged: u64,
    pub(super) later: u64,
    pub(super) refused_later: u64,
}

/// docs/spec/storage/outbox.md, Damaged
pub(super) fn rotted(dir: &Path, held: usize, length: bool) -> Result<Rotted, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-rotted-{held}-{length}"), held)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    rot(&path, held / 2, length)?;
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    let restored = store.outbox().restore();
    let refused = u64::from(restored.is_err());
    let (written, damaged) = restored.map_or((0, 0), |restored| {
        (restored.written as u64, restored.damaged as u64)
    });
    let later = u64::from(mutate(&store, "later", 1, true).is_ok());
    store.close()?;
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    let refused_later = u64::from(store.outbox().restore().is_err());
    store.close()?;
    Ok(Rotted {
        refused,
        written,
        damaged,
        later,
        refused_later,
    })
}

/// docs/spec/storage/outbox.md, Damaged
pub(super) fn revived(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-revived-{held}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&keeping())?;
    drafted(&store, held, true, 1, storage::STEP)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    rot(&path, held - 1, false)?;
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore().ok();
    start(&store)?;
    for at in 0..held {
        let write = RunWrite::Delete {
            table: DRAFTS.to_owned(),
            id: crate::fixture::minted(DRAFTS, at),
            root: true,
        };
        store.run().write(&write, ROOM, &[])?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    store.outbox().restore().ok();
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok(rows)
}

pub(super) struct Argued {
    pub(super) commit: u64,
    pub(super) open: u64,
    pub(super) resident: i64,
}

pub(super) fn argued(
    dir: &Path,
    size: usize,
    calls: usize,
    row: bool,
    receipt: bool,
) -> Result<Argued, StorageError> {
    let path = fresh(dir, &format!("scale-argued-{size}-{calls}-{row}-{receipt}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&notes())?;
    let mut commit = 0;
    for at in 0..calls {
        let args = Value::Object(Object::from([("body".to_owned(), body(size))]));
        let mut fields = Object::new();
        fields.insert("body", body(if row { size } else { 8 }));
        let encoded = Value::Object(fields).encode();
        let (usage, done) = HEAP.measure(|| -> Result<(), StorageError> {
            store.run().start(RunStart {
                device: false,
                args: Some(args),
                call: receipt.then(|| storage::RunCall {
                    mutation_id: format!("argued{at}"),
                    owner: "worker".to_owned(),
                    carried: false,
                }),
                push: Some(RunPush {
                    mutation_id: format!("argued{at}"),
                    function: "notes:put".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                }),
            })?;
            let write = RunWrite::Insert {
                table: NOTES.to_owned(),
                id: note(at),
                root: true,
            };
            store.run().write(&write, ROOM, &encoded)?;
            store.run().finish(RunFinish::Returned {
                result: receipt.then_some(Value::Null),
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })?;
            Ok(())
        });
        done?;
        commit = usage.peak;
    }
    store.close()?;
    drop(store);
    let (usage, opened) = HEAP.measure(|| reopen(&path, false));
    let store = opened?;
    store.migration().prepare(&notes())?;
    store.close()?;
    Ok(Argued {
        commit,
        open: usage.peak,
        resident: usage.live,
    })
}

/// docs/spec/storage/outbox.md, Restored
pub(super) fn retyping(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-retyped-{held}"), held)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&retyped())?;
    store.outbox().restore()?;
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok(rows)
}

#[derive(Clone, Copy)]
pub(super) enum Flaw {
    Block,
    Frame,
    Tail,
    Arena,
}

pub(super) struct Recovery {
    pub(super) answered: Option<&'static str>,
    pub(super) opens: u64,
    pub(super) held: u64,
    pub(super) applied: u64,
    pub(super) refused: bool,
    pub(super) work: lsm::counted::Tally,
}

fn slot(path: &str, name: &str) -> Result<(String, Vec<u8>), StorageError> {
    for at in 0..48 {
        let file = if at == 0 {
            path.to_owned()
        } else {
            format!("{path}-{at}")
        };
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let named = bytes
            .get(4..8)
            .and_then(|len| <[u8; 4]>::try_from(len).ok())
            .and_then(|len| usize::try_from(u32::from_le_bytes(len)).ok())
            .and_then(|len| bytes.get(8..8 + len));
        if named == Some(name.as_bytes()) {
            return Ok((file, bytes));
        }
    }
    Err(StorageError::Invariant(format!("no slot names {name}")))
}

fn slots(path: &str, prefix: &str) -> Vec<String> {
    (0..48)
        .filter_map(|at| {
            let file = if at == 0 {
                path.to_owned()
            } else {
                format!("{path}-{at}")
            };
            let bytes = std::fs::read(&file).ok()?;
            let len =
                usize::try_from(u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?)).ok()?;
            bytes
                .get(8..8 + len)
                .filter(|name| name.starts_with(prefix.as_bytes()))
                .map(|_| file)
        })
        .collect()
}

fn flip(file: &str, bytes: &mut [u8], at: usize) -> Result<(), StorageError> {
    let byte = bytes.get_mut(at).ok_or_else(|| {
        StorageError::Invariant("the probe's damage lies past the file".to_owned())
    })?;
    *byte ^= 0xff;
    std::fs::write(file, bytes).map_err(|error| io(&error))
}

const SLOT: usize = 4096;

fn arena(path: &str) -> Result<(), StorageError> {
    for name in ["store.blob.0", "store.blob.1"] {
        let (file, mut bytes) = slot(path, name)?;
        if bytes.len() > SLOT + 8 {
            return flip(&file, &mut bytes, SLOT + 6);
        }
    }
    Err(StorageError::Invariant(
        "no arena holds a record".to_owned(),
    ))
}

fn file(store: &EmbeddedStore, at: usize) -> Result<u64, StorageError> {
    upload(store, at)?;
    let id = crate::fixture::minted("_storage", at);
    let meta = store
        .file()
        .read(&id)?
        .ok_or_else(|| StorageError::Invariant("the stored file is gone".to_owned()))?;
    Ok(store
        .file()
        .body(&meta.sha256)?
        .ok_or_else(|| StorageError::Invariant("the stored file has no body".to_owned()))?
        .content)
}

fn chunk(store: &EmbeddedStore, content: u64) -> Result<bool, StorageError> {
    let mut out = vec![0; storage::CHUNK_ROOM];
    store
        .file()
        .read_chunk(content, 0, &mut out, &mut |_, _| {})
}

fn carried(carried: &[storage::Carried], prefix: &str) -> u64 {
    carried
        .iter()
        .filter(|call| call.id.starts_with(prefix))
        .count() as u64
}

fn damage(
    dir: &Path,
    written: &str,
    store: EmbeddedStore,
    flaw: Flaw,
    image: &str,
) -> Result<String, StorageError> {
    let path = if matches!(flaw, Flaw::Frame | Flaw::Tail) {
        let image = fresh(dir, image);
        for entry in std::fs::read_dir(Path::new(written).parent().unwrap_or(dir))
            .map_err(|error| io(&error))?
        {
            let entry = entry.map_err(|error| io(&error))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(rest) = name.strip_prefix("store") {
                std::fs::copy(entry.path(), format!("{image}{rest}"))
                    .map_err(|error| io(&error))?;
            }
        }
        store.close()?;
        image
    } else {
        store.close()?;
        written.to_owned()
    };
    drop(store);
    match flaw {
        Flaw::Frame | Flaw::Tail => {
            let logs = slots(&path, "store.log.");
            let (file, mut bytes) = logs
                .iter()
                .map(|log| std::fs::read(log).map(|bytes| (log.clone(), bytes)))
                .filter_map(Result::ok)
                .max_by_key(|(_, bytes)| bytes.len())
                .ok_or_else(|| StorageError::Invariant("the image holds no log".to_owned()))?;
            let word = |at: usize| {
                bytes
                    .get(at..at + 8)
                    .and_then(|word| <[u8; 8]>::try_from(word).ok())
                    .map_or(0, u64::from_le_bytes)
            };
            let mut frames = Vec::new();
            let mut at = SLOT;
            while let Some(len) = bytes
                .get(at..at + 4)
                .and_then(|len| <[u8; 4]>::try_from(len).ok())
                .map(u32::from_le_bytes)
                .filter(|&len| len > 0)
            {
                frames.push((at, word(at + 8), word(at + 16)));
                at += 24 + len as usize;
            }
            let vouched: Vec<usize> = frames
                .windows(2)
                .filter(|pair| pair[1].2 > pair[0].1)
                .map(|pair| pair[0].0)
                .collect();
            let target = match flaw {
                Flaw::Tail => frames.last().map(|frame| frame.0),
                _ => vouched.get(vouched.len() / 2).copied(),
            }
            .ok_or_else(|| StorageError::Invariant("the log holds no frame".to_owned()))?;
            flip(&file, &mut bytes, target + 24)?;
        }
        Flaw::Arena => arena(&path)?,
        Flaw::Block => {}
    }
    Ok(path)
}

/// The core's close and reopen of an ended instance, played with the instance still held.
pub(super) fn corrupt(dir: &Path, n: usize, flaw: Flaw) -> Result<Recovery, StorageError> {
    let label = match flaw {
        Flaw::Block => "block",
        Flaw::Frame => "frame",
        Flaw::Tail => "tail",
        Flaw::Arena => "arena",
    };
    let written = fresh(dir, &format!("scale-corrupt-{label}-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&written)?;
    let open =
        |path: &str| EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now);
    let store = open(&written)?;
    store.migration().prepare(&notes())?;
    let content = file(&store, 0)?;
    for at in 0..n {
        put(&store, &format!("held{at}"), at)?;
        store.wal().fence_write()?;
    }
    for at in 0..n {
        let mutation = format!("done{at}");
        let seq = put(&store, &mutation, n + at)?;
        applied(&store, &mutation, seq)?;
        store.wal().fence_write()?;
    }
    put(&store, "last", 2 * n)?;
    store.wal().fence_write()?;
    let path = damage(
        dir,
        &written,
        store,
        flaw,
        &format!("scale-corrupt-{label}-{n}-image"),
    )?;
    let mut before = storage::FILES.read();
    let mut opens = 1;
    let mut answered = None;
    let mut store = open(&path)?;
    let met = match flaw {
        Flaw::Block => {
            for segment in slots(&path, "store.segment.") {
                let mut bytes = std::fs::read(&segment).map_err(|error| io(&error))?;
                for at in (SLOT..bytes.len()).step_by(512) {
                    bytes[at] ^= 0xff;
                }
                std::fs::write(&segment, &bytes).map_err(|error| io(&error))?;
            }
            store.outbox().carry().err()
        }
        Flaw::Arena => chunk(&store, content).err(),
        Flaw::Frame | Flaw::Tail => None,
    };
    if let Some(error) = met {
        answered = Some(error.code());
        if !store.ended() {
            return Err(StorageError::Invariant(
                "the damage did not end the instance".to_owned(),
            ));
        }
        store.close_step().ok();
        let ended = store;
        before = storage::FILES.read();
        store = open(&path)?;
        drop(ended);
        opens += 1;
    }
    let calls = store.outbox().carry()?;
    let after = storage::FILES.read();
    let work =
        before
            .iter()
            .zip(after)
            .fold(lsm::counted::Tally::default(), |sum, (before, after)| {
                let done = after.since(*before);
                lsm::counted::Tally {
                    writes: sum.writes + done.writes,
                    bytes: sum.bytes + done.bytes,
                    syncs: sum.syncs + done.syncs,
                    reads: sum.reads + done.reads,
                    fetched: sum.fetched + done.fetched,
                    ..sum
                }
            });
    store.migration().prepare(&notes())?;
    let content = file(&store, 1)?;
    arena(&path)?;
    let again = chunk(&store, content).is_err() && store.ended();
    store.close_step().ok();
    let refused = again
        && open(&path)
            .err()
            .is_some_and(|error| error.code() == "EMBEDDED_STORE_INCOMPATIBLE");
    drop(store);
    Ok(Recovery {
        answered,
        opens,
        held: carried(&calls, "held"),
        applied: carried(&calls, "done"),
        refused,
        work,
    })
}
