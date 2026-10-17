//! The v2 engine's parity driver (`arch/architecture-v2.md` §11 G14), the Rust half of
//! `packages/embedded/bench/walker/v2.ts`: a trace's transactions are typed by `writers` devices
//! in turn, each a record resolved on its device's `B` (its canonical copy with its in-flight
//! records folded), and the sequencer places a device's oldest record at the head whenever it
//! holds `k` in flight, after which that device learns the head. Every entry's canonical ops, the
//! head's view root and every device's convergence are printed as one JSON line per trace. After
//! every eighth placement the head collects at the floor every device's pin holds (§8.2, §8.3):
//! the tombstones it has passed are dropped by an entry of their own, which every device applies,
//! unless a record still in flight names them (an origin or a delete's end: §8.2's rule 2) or they
//! lie in the gap after an in-flight insert's left, where its derived right origin can lie, and
//! the dropped runs it and their `named` watermark have passed are purged at the head unless
//! an override carries or names them (FIX 3). Devices never purge. `walker/collect.ts` is the same.
//! A rich replay types the same trace into a rich text and marks a span after every third
//! transaction, by the rule `walker/v2.ts` `Race.marking` shares, so the marks are held to the same
//! digests. With `reclaims`, the device about to type every `reclaims`-th transaction is reclaimed
//! first (§3.5): it takes a fresh writer, which its records in flight move to, and the head and the
//! device give the fresh writer the old one's frame, so a device reclaimed again chains its
//! writers.

use std::collections::VecDeque;
use std::time::Instant;

use sequence::v2::{
    Edit, EditForm, Hashes, Item, Key, Memory, Mint, Node, Nodes, Op, OpForm, Order, Page, Placing,
    Tag, Text, TextEdit, Under, FOLD,
};
use sequence::{Change, Id, Writer};
use serde_json::{json, Value as Json};
use value::Value;

/// FNV-1a over 32 bits, as the TypeScript half computes it.
struct Fnv(u32);

impl Fnv {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u32::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0193);
        }
    }
}

/// A record as its device pushed it.
struct Rec {
    base: u64,
    edits: Vec<EditForm>,
}

/// A record's entry, or (writer `DROP`) a drop's: the stretches it took out of every view.
struct Entry {
    writer: usize,
    rec: Rec,
    ops: Vec<OpForm>,
    drops: Vec<(Id, u32)>,
}

/// The writer a drop entry names.
const DROP: usize = usize::MAX;

/// Collection runs after every placement whose seq is a multiple of this.
const COLLECT: u64 = 8;

/// One device: its canonical copy of the field, the head seq it holds, and its records in flight.
struct Device {
    text: Text,
    mint: Mint,
    writer: Writer,
    known: u64,
    inflight: VecDeque<Rec>,
    reclaims: u64,
}

impl Device {
    fn pin(&self) -> u64 {
        self.inflight
            .iter()
            .map(|rec| rec.base)
            .fold(self.known, u64::min)
    }
}

struct Race {
    rich: bool,
    /// Every this many transactions, the device about to type is reclaimed; never at 0.
    reclaims: u64,
    reclaimed: u64,
    text: Text,
    entries: Vec<Entry>,
    devices: Vec<Device>,
    k: usize,
    parted: u64,
    /// When to read the head's root: after every placement, at batch ends drawn from a seed, or
    /// only at the end; and the roots read, by seq.
    roots: Roots,
    read: Vec<(u64, [u8; 32])>,
    /// Stretches dropped and runs purged at the head.
    dropped: u64,
    purged: u64,
}

/// When a replay reads the head's root.
#[derive(Clone, Copy)]
enum Roots {
    Every,
    Batches(u64),
    End,
}

fn encode(op: &OpForm) -> Vec<u8> {
    Op {
        path: Vec::new(),
        form: op.clone(),
    }
    .encode()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        for nibble in [byte >> 4, byte & 0xf] {
            out.push(char::from(b"0123456789abcdef"[usize::from(nibble)]));
        }
    }
    out
}

/// The mark a rich replay adds to transaction `at`, over a text of `len` scalars: after every
/// third, a span from `(at·7) mod len` of `1 + at mod 11` scalars, under `b` or `i` in turn,
/// retracted every fifth.
fn marking(at: u64, len: u64) -> Result<Option<Change>, String> {
    if !at.is_multiple_of(3) || len == 0 {
        return Ok(None);
    }
    let from = (at * 7) % len;
    let to = len.min(from + 1 + at % 11);
    let rank = |rank: u64| u32::try_from(rank).map_err(|error| error.to_string());
    Ok(Some(Change::Mark {
        from: rank(from)?,
        to: rank(to)?,
        key: if at.is_multiple_of(2) { "b" } else { "i" }.to_owned(),
        value: (!at.is_multiple_of(5)).then_some(Value::Boolean(true)),
        covers: Vec::new(),
    }))
}

fn text(rich: bool) -> Text {
    if rich {
        Text::rich(0)
    } else {
        Text::new(0)
    }
}

impl Race {
    fn new(writers: usize, k: usize, roots: Roots, rich: bool, reclaims: u64) -> Self {
        Self {
            rich,
            reclaims,
            reclaimed: 0,
            roots,
            read: Vec::new(),
            text: text(rich),
            entries: Vec::new(),
            devices: (0..writers)
                .map(|at| {
                    let writer = Writer::replica(&format!("w{at}"));
                    Device {
                        text: text(rich),
                        mint: Mint::new(writer, 0),
                        writer,
                        known: 0,
                        inflight: VecDeque::new(),
                        reclaims: 0,
                    }
                })
                .collect(),
            k,
            parted: 0,
            dropped: 0,
            purged: 0,
        }
    }

    /// Device `w` takes a fresh writer, and the head and the device give it the old one's frame.
    fn reclaim(&mut self, w: usize) {
        let device = &mut self.devices[w];
        device.reclaims += 1;
        let old = device.writer;
        let fresh = Writer::replica(&format!("w{w}r{}", device.reclaims));
        device.text.reclaim(old, fresh);
        device.writer = fresh;
        device.mint = Mint::new(fresh, device.mint.clock);
        self.text.reclaim(old, fresh);
        self.reclaimed += 1;
    }

    /// Device `w` types transaction `at`'s `patches` as one record.
    fn author(&mut self, w: usize, at: u64, patches: &[Json]) -> Result<(), String> {
        if self.reclaims > 0 && (at + 1).is_multiple_of(self.reclaims) {
            self.reclaim(w);
        }
        let rich = self.rich;
        let device = &mut self.devices[w];
        let mut text = device.text.clone();
        for (at, rec) in device.inflight.iter().enumerate() {
            let mut op = 0u32;
            for edit in &rec.edits {
                let placing = Placing {
                    writer: device.writer,
                    base: rec.base,
                    pin: 0,
                    seq: FOLD + at as u64,
                    own: true,
                    names: false,
                };
                text.place(edit, &placing, &mut op)
                    .map_err(|error| error.to_string())?;
            }
        }
        let mut len = text.order.visible();
        let mut changes = Vec::new();
        for patch in patches {
            let index = patch[0].as_u64().ok_or("a patch index")?;
            let remove = patch[1].as_u64().ok_or("a patch removal")?;
            let insert = patch[2].as_str().ok_or("a patch insertion")?;
            let pos = index.min(len);
            let del = remove.min(len - pos);
            if del > 0 {
                changes.push(Change::Delete {
                    rank: u32::try_from(pos).map_err(|error| error.to_string())?,
                    len: u32::try_from(del).map_err(|error| error.to_string())?,
                });
                len -= del;
            }
            if !insert.is_empty() {
                changes.push(Change::Insert {
                    rank: u32::try_from(pos).map_err(|error| error.to_string())?,
                    text: insert.to_owned(),
                });
                len += insert.chars().count() as u64;
            }
        }
        if rich {
            changes.extend(marking(at, len)?);
        }
        if changes.is_empty() {
            return Ok(());
        }
        let placing = Placing {
            writer: device.writer,
            base: device.known,
            pin: 0,
            seq: FOLD + device.inflight.len() as u64,
            own: true,
            names: false,
        };
        let edits = text
            .resolve(changes.clone(), &placing, &mut device.mint)
            .map_err(|error| error.to_string())?;
        if edits.is_empty() {
            return Ok(());
        }
        let base = device.known;
        device.inflight.push_back(Rec { base, edits });
        while self.devices[w].inflight.len() >= self.k {
            self.place(w)?;
        }
        Ok(())
    }

    /// The sequencer places device `w`'s oldest record at the head; the device then learns it.
    fn place(&mut self, w: usize) -> Result<(), String> {
        let Some(rec) = self.devices[w].inflight.pop_front() else {
            return Ok(());
        };
        let seq = self.entries.len() as u64 + 1;
        let writer = self.devices[w].writer;
        let mut op = 0u32;
        let mut ops = Vec::new();
        for edit in &rec.edits {
            let placing = Placing {
                writer,
                base: rec.base,
                pin: 0,
                seq,
                own: true,
                names: true,
            };
            for placed in self
                .text
                .place(edit, &placing, &mut op)
                .map_err(|error| error.to_string())?
            {
                ops.push(placed.op);
            }
        }
        let read = match self.roots {
            Roots::Every => true,
            Roots::Batches(seed) => {
                let mut mixed = (seed ^ seq).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                mixed ^= mixed >> 29;
                mixed.is_multiple_of(7)
            }
            Roots::End => false,
        };
        if read {
            let root = self
                .text
                .root(&mut Hashes::default())
                .map_err(|error| error.to_string())?;
            self.read.push((seq, root));
        }
        self.entries.push(Entry {
            writer: w,
            rec,
            ops,
            drops: Vec::new(),
        });
        self.learn(w)?;
        let pin = self.devices[w].pin();
        self.text
            .expire(writer, pin)
            .map_err(|error| error.to_string())?;
        if seq.is_multiple_of(COLLECT) {
            self.collect()?;
        }
        Ok(())
    }

    /// Collection at the floor every device's pin holds: the tombstones it has passed dropped by
    /// an entry of their own, then the dropped runs it has passed purged at the head.
    fn collect(&mut self) -> Result<(), String> {
        let floor = self
            .devices
            .iter()
            .map(Device::pin)
            .min()
            .unwrap_or(u64::MAX);
        let mut held: Vec<Id> = Vec::new();
        let mut gaps: Vec<(u64, u64)> = Vec::new();
        let order = &self.text.order;
        for device in &self.devices {
            for rec in &device.inflight {
                for edit in &rec.edits {
                    match edit {
                        EditForm::Text(TextEdit::Insert { left, right, .. }) => {
                            held.extend(left.iter().chain(right));
                            // The tombstones after its left, up to the next visible item, where its
                            // placement's derived right origin can lie.
                            let from = match left {
                                Some(id) => order
                                    .locate(id)
                                    .map_err(|error| error.to_string())?
                                    .map_or(0, |spot| spot.total + 1),
                                None => 0,
                            };
                            let rank = order
                                .visible_before(from)
                                .map_err(|error| error.to_string())?;
                            let to = order
                                .seek_visible(rank)
                                .map_err(|error| error.to_string())?
                                .map_or_else(|| order.total(), |spot| spot.total);
                            gaps.push((from, to));
                        }
                        EditForm::Text(TextEdit::Delete(range)) => {
                            held.extend([range.first, range.last]);
                        }
                        _ => {}
                    }
                }
            }
        }
        let drops = drops(&self.text, floor, &held, &gaps)?;
        if !drops.is_empty() {
            let seq = self.entries.len() as u64 + 1;
            drop_runs(&mut self.text.order, &drops, seq)?;
            self.dropped += drops.len() as u64;
            self.entries.push(Entry {
                writer: DROP,
                rec: Rec {
                    base: 0,
                    edits: Vec::new(),
                },
                ops: Vec::new(),
                drops,
            });
        }
        self.purged += purge(&mut self.text, floor)?;
        Ok(())
    }

    /// Device `w` applies every entry up to the head: its own by placing them, as the head did.
    fn learn(&mut self, w: usize) -> Result<(), String> {
        let device = &mut self.devices[w];
        while device.known < self.entries.len() as u64 {
            let seq = device.known + 1;
            let entry =
                &self.entries[usize::try_from(seq - 1).map_err(|error| error.to_string())?];
            if entry.writer == DROP {
                drop_runs(&mut device.text.order, &entry.drops, seq)?;
            } else if entry.writer == w {
                let mut op = 0u32;
                let mut ops = Vec::new();
                for edit in &entry.rec.edits {
                    let placing = Placing {
                        writer: device.writer,
                        base: entry.rec.base,
                        pin: 0,
                        seq,
                        own: true,
                        names: true,
                    };
                    for placed in device
                        .text
                        .place(edit, &placing, &mut op)
                        .map_err(|error| error.to_string())?
                    {
                        ops.push(placed.op);
                    }
                }
                if ops.iter().map(encode).ne(entry.ops.iter().map(encode)) {
                    self.parted += 1;
                }
            } else {
                for (index, op) in entry.ops.iter().enumerate() {
                    let tag = Tag::new(
                        seq,
                        u32::try_from(index).map_err(|error| error.to_string())?,
                    );
                    device
                        .text
                        .apply(op, tag, None)
                        .map_err(|error| error.to_string())?;
                }
            }
            device.known = seq;
        }
        let pin = device.pin();
        device
            .text
            .expire(device.writer, pin)
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Place every record still in flight, writer by writer in turn, then let every device learn.
    fn drain(&mut self) -> Result<(), String> {
        loop {
            let mut any = false;
            for w in 0..self.devices.len() {
                if !self.devices[w].inflight.is_empty() {
                    self.place(w)?;
                    any = true;
                }
            }
            if !any {
                break;
            }
        }
        for w in 0..self.devices.len() {
            self.learn(w)?;
        }
        Ok(())
    }
}

/// The tombstones the head may drop at `floor`, a run's rest at a time: none in a run that holds
/// an id a record in flight names (`held`), or that meets the gap after an in-flight insert's left
/// (`gaps`), where its placement's derived right origin can lie.
fn drops(
    text: &Text,
    floor: u64,
    held: &[Id],
    gaps: &[(u64, u64)],
) -> Result<Vec<(Id, u32)>, String> {
    let order = &text.order;
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = order
        .find(
            at,
            order.total(),
            &|summary| summary.undropped > summary.visible,
            &|run| {
                !run.visible()
                    && run.retracted().is_none()
                    && run.dropped.is_none()
                    && run.removed() <= floor
                    && run.named <= floor
                    && !held.iter().any(|id| run.offset(id).is_some())
            },
            false,
        )
        .map_err(|error| error.to_string())?
    {
        let spot = order
            .seek(found)
            .map_err(|error| error.to_string())?
            .ok_or("collect: a found run past the order")?;
        let len = spot.run.len - spot.offset;
        let end = found + u64::from(len);
        if !gaps.iter().any(|(from, to)| found < *to && end > *from) {
            out.push((spot.id(), len));
        }
        at = end;
    }
    Ok(out)
}

/// Drop `drops` at `seq`.
fn drop_runs(order: &mut Order, drops: &[(Id, u32)], seq: u64) -> Result<(), String> {
    for (first, len) in drops {
        order
            .drop_run(first, *len, seq)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Purge every dropped run the floor and its `named` watermark have passed; answers how many.
fn purge(text: &mut Text, floor: u64) -> Result<u64, String> {
    let mut held: Vec<Id> = Vec::new();
    for override_ in &text.overrides {
        held.push(override_.first);
        if let Under::After(id) = override_.under {
            held.push(id);
        }
    }
    let mut purged = 0;
    let mut at = 0;
    loop {
        let order = &text.order;
        let Some(found) = order
            .find(
                at,
                order.total(),
                &|summary| summary.undropped < summary.total,
                &|run| {
                    run.dropped.is_some_and(|dropped| dropped <= floor)
                        && run.named <= floor
                        && !held.iter().any(|id| run.offset(id).is_some())
                },
                true,
            )
            .map_err(|error| error.to_string())?
        else {
            break;
        };
        let spot = order
            .seek(found)
            .map_err(|error| error.to_string())?
            .ok_or("collect: a found run past the order")?;
        let first = spot.id();
        let len = spot.run.len;
        text.order
            .purge(&first, len)
            .map_err(|error| error.to_string())?;
        purged += 1;
        at = found;
    }
    Ok(purged)
}

/// Every page the tops reach, from `store`, top first, each tree's subtrees last child first.
fn pages(store: &dyn Nodes, tops: &[Key]) -> Result<Vec<std::sync::Arc<Page>>, String> {
    let mut out = Vec::new();
    for top in tops {
        let mut stack = vec![top.clone()];
        while let Some(key) = stack.pop() {
            let page = store.read(&key).map_err(|error| error.to_string())?;
            // A group's pages share its key, which their parent names once a page.
            let mut push = |child: &Key| {
                if stack.last() != Some(child) {
                    stack.push(child.clone());
                }
            };
            match &*page {
                Page::Order(order) => {
                    if let sequence::v2::Body::Branch(children) = &order.body {
                        for child in children {
                            push(&child.key);
                        }
                    }
                }
                Page::View(view) => {
                    for item in &view.items {
                        if let Node::Page(child) = &item.node {
                            push(child);
                        }
                    }
                }
            }
            out.push(page);
        }
    }
    Ok(out)
}

/// Replay the trace at `path` with the head's root read as `roots` says. With `hold`, the first
/// device types its first transaction and nothing more, its record in flight until the end, so
/// its pin holds the floor every collection reads.
fn run(
    path: &str,
    writers: usize,
    k: usize,
    roots: Roots,
    rich: bool,
    reclaims: u64,
    hold: bool,
) -> Result<Race, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let loaded: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let txns = loaded["txns"].as_array().ok_or("a trace's transactions")?;
    let mut race = Race::new(writers, k, roots, rich, reclaims);
    for (at, txn) in txns.iter().enumerate() {
        let patches = txn["patches"].as_array().ok_or("a transaction's patches")?;
        if hold && at % writers == 0 && at > 0 {
            continue;
        }
        race.author(at % writers, at as u64, patches)?;
    }
    race.drain()?;
    Ok(race)
}

/// What convergence and the text digest compare: a plain text's string, or a rich text's value
/// encoded.
fn rendered(text: &Text, rich: bool) -> Result<Vec<u8>, String> {
    if rich {
        Ok(text.value().map_err(|error| error.to_string())?.encode())
    } else {
        Ok(text
            .render()
            .map_err(|error| error.to_string())?
            .into_bytes())
    }
}

/// The digest of the head's pages, persisted once at its seq.
fn persisted(text: &mut Text, seq: u64) -> Result<u32, String> {
    let mut store = Memory::new();
    store.stamp(seq);
    let tops = text
        .persist(&mut store, &mut Hashes::default())
        .map_err(|error| error.to_string())?;
    let mut keys: Vec<Key> = tops.order.iter().map(|top| top.key.clone()).collect();
    for top in [&tops.view, &tops.marks] {
        if let Some(Item {
            node: Node::Page(key),
            ..
        }) = top
        {
            keys.push(key.clone());
        }
    }
    let mut digest = Fnv(0x811c_9dc5);
    for page in pages(&store, &keys)? {
        digest.bytes(&page.encode());
    }
    Ok(digest.0)
}

/// Replay the trace at `path` and answer its line; `rich` types it into a rich text, and a
/// device is reclaimed every `reclaims` transactions (never at 0).
pub(super) fn replay(
    path: &str,
    writers: usize,
    k: usize,
    rich: bool,
    reclaims: u64,
) -> Result<Json, String> {
    let started = Instant::now();
    let mut race = run(path, writers, k, Roots::End, rich, reclaims, false)?;
    let ms = started.elapsed().as_secs_f64() * 1e3;
    // A root read after every placement, at batch ends, or once at the end is one root: the view
    // projected over whatever changed since the last read.
    let every = run(path, writers, k, Roots::Every, rich, reclaims, false)?;
    let batches = run(
        path,
        writers,
        k,
        Roots::Batches(0x5eed),
        rich,
        reclaims,
        false,
    )?;
    let mut roots = Fnv(0x811c_9dc5);
    for (_, root) in &every.read {
        roots.bytes(root);
    }
    let sampled: std::collections::HashMap<u64, [u8; 32]> = every.read.iter().copied().collect();
    let parted_roots = batches
        .read
        .iter()
        .filter(|(seq, root)| sampled.get(seq) != Some(root))
        .count();
    let mut digest = Fnv(0x811c_9dc5);
    let mut edits = Fnv(0x811c_9dc5);
    let mut ops = 0u64;
    for entry in &race.entries {
        for op in &entry.ops {
            digest.bytes(&encode(op));
            ops += 1;
        }
        digest.bytes(&[0xff]);
        for (first, len) in &entry.drops {
            digest.bytes(&first.bytes());
            digest.bytes(&len.to_be_bytes());
        }
        for edit in &entry.rec.edits {
            let mut out = value::Writer::new();
            Edit {
                path: Vec::new(),
                form: edit.clone(),
            }
            .write(&mut out);
            edits.bytes(&out.finish());
        }
        edits.bytes(&[0xff]);
    }
    let head = rendered(&race.text, rich)?;
    let last = race
        .text
        .root(&mut Hashes::default())
        .map_err(|error| error.to_string())?;
    let parted_roots =
        parted_roots + usize::from(every.read.last().map(|(_, root)| *root) != Some(last));
    let root = hex(&last);
    let pages_digest = persisted(&mut race.text, race.entries.len() as u64)?;
    let mut converged = 0;
    for device in &mut race.devices {
        let rendered = rendered(&device.text, rich)?;
        let reached = hex(&device
            .text
            .root(&mut Hashes::default())
            .map_err(|error| error.to_string())?);
        if rendered == head && reached == root {
            converged += 1;
        }
    }
    let mut rendered = Fnv(0x811c_9dc5);
    rendered.bytes(&head);
    Ok(json!({
        "trace": path,
        "writers": writers,
        "k": k,
        "records": race.entries.len(),
        "ops": ops,
        "digest": digest.0,
        "edits": edits.0,
        "text": rendered.0,
        "root": root,
        "roots": roots.0,
        "rootsRead": every.read.len() + batches.read.len(),
        "rootsParted": parted_roots,
        "pages": pages_digest,
        "parted": race.parted,
        "dropped": race.dropped,
        "purged": race.purged,
        "reclaimed": race.reclaimed,
        "converged": format!("{converged}/{writers}"),
        "ms": ms,
    }))
}

/// The trace at `path` typed by `writers` devices with `k` in flight while the first device holds
/// the floor: the records placed, and the order's descents the head and every
/// device took for them.
pub(super) fn held(path: &str, writers: usize, k: usize) -> Result<(u64, u64), String> {
    let race = run(path, writers, k, Roots::End, false, 0, true)?;
    let reads = race.text.order.reads()
        + race
            .devices
            .iter()
            .map(|device| device.text.order.reads())
            .sum::<u64>();
    Ok((race.entries.len() as u64, reads))
}
