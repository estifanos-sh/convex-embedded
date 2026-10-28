//! The v2 engine's parity driver (gate G14), the Rust half of
//! `packages/embedded/bench/walker/v2.ts`: a trace's transactions are typed by `writers` devices
//! in turn, each a record resolved on its device's `B` (its canonical copy with its in-flight
//! records folded), and the sequencer places a device's oldest record at the head whenever it
//! holds `k` in flight, after which that device learns the head. Every entry's canonical ops, the
//! head's view root and every device's convergence are printed as one JSON line per trace. After
//! every eighth placement the head collects at the floor every device's pin holds
//! (docs/spec/fields/drops.yaml, Drop): the tombstones it has passed are dropped, unless a record
//! still in flight names them (a left origin or a delete's end), and the dropped runs it and their
//! `named` watermark have passed are purged at the head unless an override carries or names them.
//! Devices never purge. `walker/collect.ts` is the same. A rich replay types the same trace into a
//! rich text and marks a span after every third transaction, by the rule `walker/v2.ts`
//! `Race.marking` shares, so the marks are held to the same digests. With `reclaims`, the device
//! about to type every `reclaims`-th transaction is reclaimed first: it takes a fresh writer, which
//! its records in flight move to, and the head and the device give the fresh writer the old one's
//! frame, so a device reclaimed again chains its writers.
//!
//! A record's seq is its commit ordinal, and a drop takes none: it carries the ordinal of the
//! commit it rides with and applies after it (docs/spec/fields/drops.yaml, Ordinal), so the device
//! whose commit it is learns both together. The checks of ARCHITECTURE.md §5: a cuts pass runs a
//! commit behind every device, so every record sampled at a base is known before the cut at that
//! base: at each cut it persists its copy of the head, folds the next interval onto the cut
//! reopened from its pages and compares roots (a) and the pages it persists (d), and resolves the
//! sampled records on `B` read from the cut at their base with their own records folded (b).
//! Collection at seeded positions and none at all must place the same ops (e); a record whose
//! placement exceeds `void` fragments writes nothing (f); every insert the head places is checked
//! against the scan the order's descents replaced (g). What a replay holds is what is live: the log
//! entries some device has yet to learn, the cuts pass's steps and samples a commit behind, and
//! running digests.

use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Instant;

use sequence::v2::{
    absent, known, Edit, EditForm, Frame, Hashes, Integrate, Item, Key, Memory, Mint, Node, Nodes,
    Op, OpForm, Order, Page, Placing, Roots as Tops, Spot, Tag, Text, TextEdit, Under, FOLD,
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
#[derive(Clone)]
struct Rec {
    base: u64,
    edits: Vec<EditForm>,
}

/// A record's entry, or (writer `DROP`) a drop's: the stretches it took out of every view. `ord`
/// is the record's commit ordinal, or the ordinal of the commit a drop rides with.
struct Entry {
    writer: usize,
    author: Writer,
    rec: Rec,
    ops: Vec<OpForm>,
    drops: Vec<(Id, u32)>,
    ord: u64,
    voided: bool,
}

/// One step the head took, as the cuts pass replays it.
#[derive(Clone)]
enum Step {
    Place(Rc<Entry>),
    Expire(Writer, u64),
    Drop(Rc<Entry>),
    Purge(u64),
    Reclaim(Writer, Writer),
}

/// Where the head collects: after every eighth placement, at seeded placements, or never.
#[derive(Clone, Copy)]
enum Policy {
    Every,
    Seeded(u64),
    Never,
}

/// A record sampled for (b): its device's base, writer, records in flight, changes and mint
/// clock, and what its overlay resolved and rendered.
struct Authored {
    base: u64,
    writer: Writer,
    inflight: Vec<Rec>,
    changes: Vec<Change>,
    clock: u64,
    edits: Vec<u8>,
    rendered: Vec<u8>,
}

/// The writer a drop entry names.
const DROP: usize = usize::MAX;

/// Collection runs after every placement whose log position is a multiple of this.
const COLLECT: u64 = 8;

/// The seed of the batch ends at which a replay reads the head's root (`Roots::Batches`).
const BATCHES: u64 = 0x5eed;

/// One device: its canonical copy of the field, the log position and the ordinal it holds, and
/// its records in flight.
struct Device {
    text: Text,
    mint: Mint,
    writer: Writer,
    known: usize,
    ord: u64,
    inflight: VecDeque<Rec>,
    reclaims: u64,
}

impl Device {
    fn pin(&self) -> u64 {
        self.inflight
            .iter()
            .map(|rec| rec.base)
            .fold(self.ord, u64::min)
    }
}

/// When a replay reads the head's root.
#[derive(Clone, Copy)]
enum Roots {
    Every,
    Batches,
    End,
}

/// The roots a replay read: their digest and count, the last, and those read at batch ends, which
/// a replay reading every root is compared with one reading at batch ends by.
struct Read {
    digest: Fnv,
    count: u64,
    last: Option<[u8; 32]>,
    batches: Vec<(u64, [u8; 32])>,
}

/// The log as the line reports it, digested as it grows: every entry's ops, drops and edits, and
/// the record entries' ops, edits and ordinals, which (e) compares across collection policies.
struct Tally {
    digest: Fnv,
    edits: Fnv,
    ops: u64,
    placed: Fnv,
    placed_edits: Fnv,
    ords: Fnv,
}

impl Tally {
    fn add(&mut self, entry: &Entry) {
        let record = entry.writer != DROP;
        for op in &entry.ops {
            let bytes = encode(op);
            self.digest.bytes(&bytes);
            if record {
                self.placed.bytes(&bytes);
            }
            self.ops += 1;
        }
        self.digest.bytes(&[0xff]);
        for (first, len) in &entry.drops {
            self.digest.bytes(&first.bytes());
            self.digest.bytes(&len.to_be_bytes());
        }
        for edit in &entry.rec.edits {
            self.edits.bytes(&edits_bytes(std::slice::from_ref(edit)));
        }
        self.edits.bytes(&[0xff]);
        if record {
            self.placed.bytes(&[0xff]);
            self.placed_edits.bytes(&edits_bytes(&entry.rec.edits));
            self.ords.bytes(format!("{},", entry.ord).as_bytes());
        }
    }

    const fn placements(&self) -> (u32, u32, u32) {
        (self.placed.0, self.placed_edits.0, self.ords.0)
    }
}

/// What the head's placements counted: inserts the scan oracle (g) checked, those whose
/// destination parted from the scan's and those on a branch an override shapes; the order-tree
/// nodes the placements' descents stepped onto and the items the scan compared, in all and at
/// most for one; the most own runs (`Order::own`) the head held after a placement; the order
/// reads of the head's placements, and those the checks took.
#[derive(Default)]
struct Checked {
    indexed: u64,
    parted: u64,
    framed: u64,
    visits: u64,
    most: u64,
    scanned: u64,
    scanned_most: u64,
    own_most: u64,
    work: u64,
    reads: u64,
}

/// The placement the order's descents replaced, kept as the oracle (g) holds them to: from the
/// item after the left origin it passes every item the record could not know that stands in the
/// left origin's subtree, one item at a time. Answers the item before the destination and the
/// items it compared.
fn scan(
    order: &Order,
    frame: &Frame,
    base: u64,
    left: Option<&Spot>,
) -> Result<(Option<Id>, u64), sequence::Error> {
    let signed = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    let total = frame.total();
    let my_left = left.map(|spot| frame.branch(spot.total));
    let start = my_left.map_or(0, |at| at + 1);
    let mine = my_left.map_or(-1, signed);
    let mut dest = start;
    let mut at = start;
    let mut scanned = 0u64;
    while at < total {
        let spot = frame
            .seek(order, at)?
            .ok_or_else(|| sequence::Error::mismatch("scan: a branch position past the order"))?;
        if absent(spot.run.dropped, base) {
            at = frame.present(order, at, base)?;
            continue;
        }
        if known(spot.tag().seq, order.author(&spot.run), base, frame.writer) {
            break;
        }
        scanned += 1;
        let theirs = match spot.parent() {
            Some(parent) => signed(
                frame.branch(
                    order
                        .locate(&parent)?
                        .ok_or_else(|| sequence::Error::mismatch("scan: a parent not held"))?
                        .total,
                ),
            ),
            None => -1,
        };
        if theirs < mine {
            break;
        }
        let rest = u64::from(spot.run.len - spot.offset);
        at = (at + rest).min(frame.span(at));
        dest = at;
    }
    let pred = match (dest, left) {
        (0, _) => None,
        (at, Some(spot)) if at == start => Some(spot.id()),
        (at, _) => order.seek(frame.unbranch(at - 1))?.map(|spot| spot.id()),
    };
    Ok((pred, scanned))
}

/// How a replay runs: its roots, collection, void limit, (b) sampling and cuts, and whether the
/// head's inserts are checked against the scan (g).
#[derive(Clone, Copy)]
struct Mode {
    roots: Roots,
    policy: Policy,
    void: Option<usize>,
    sample: u64,
    every: u64,
    check: bool,
}

struct Race {
    rich: bool,
    /// Every this many transactions, the device about to type is reclaimed; never at 0.
    reclaims: u64,
    reclaimed: u64,
    text: Text,
    /// The log from position `first` on: the entries some device has yet to learn.
    entries: VecDeque<Rc<Entry>>,
    first: usize,
    logged: usize,
    devices: Vec<Device>,
    k: usize,
    ord: u64,
    parted: u64,
    mode: Mode,
    read: Read,
    voided: u64,
    tally: Tally,
    checked: Checked,
    cutter: Option<Cutter>,
    /// Stretches dropped and runs purged at the head.
    dropped: u64,
    purged: u64,
}
fn encode(op: &OpForm) -> Vec<u8> {
    Op {
        path: Vec::new(),
        form: op.clone(),
    }
    .encode()
}

fn edits_bytes(edits: &[EditForm]) -> Vec<u8> {
    let mut out = value::Writer::new();
    for edit in edits {
        Edit {
            path: Vec::new(),
            form: edit.clone(),
        }
        .write(&mut out, &mut sequence::v2::codec::Writers::default());
    }
    out.finish()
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

fn mixed(seed: u64, seq: u64) -> u64 {
    let mut mixed = (seed ^ seq).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    mixed ^= mixed >> 29;
    mixed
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

#[expect(
    clippy::needless_pass_by_value,
    reason = "the shape `map_err` hands it, an error ending the race"
)]
fn err(error: sequence::Error) -> String {
    error.to_string()
}

impl Default for Fnv {
    fn default() -> Self {
        Self(0x811c_9dc5)
    }
}

impl Race {
    fn new(writers: usize, k: usize, mode: Mode, rich: bool, reclaims: u64) -> Self {
        Self {
            rich,
            reclaims,
            reclaimed: 0,
            text: text(rich),
            entries: VecDeque::new(),
            first: 0,
            logged: 0,
            devices: (0..writers)
                .map(|at| {
                    let writer = Writer::replica(&format!("w{at}"));
                    Device {
                        text: text(rich),
                        mint: Mint::new(writer, 0),
                        writer,
                        known: 0,
                        ord: 0,
                        inflight: VecDeque::new(),
                        reclaims: 0,
                    }
                })
                .collect(),
            k,
            ord: 0,
            parted: 0,
            mode,
            read: Read {
                digest: Fnv::default(),
                count: 0,
                last: None,
                batches: Vec::new(),
            },
            voided: 0,
            tally: Tally {
                digest: Fnv::default(),
                edits: Fnv::default(),
                ops: 0,
                placed: Fnv::default(),
                placed_edits: Fnv::default(),
                ords: Fnv::default(),
            },
            checked: Checked::default(),
            cutter: (mode.sample > 0).then(|| Cutter::new(rich, mode.every)),
            dropped: 0,
            purged: 0,
        }
    }

    fn step(&mut self, step: Step) {
        if let Some(cutter) = &mut self.cutter {
            cutter.steps.push_back(step);
        }
    }

    fn log(&mut self, entry: Entry) -> Rc<Entry> {
        self.tally.add(&entry);
        let entry = Rc::new(entry);
        self.entries.push_back(Rc::clone(&entry));
        self.logged += 1;
        entry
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
        self.step(Step::Reclaim(old, fresh));
        self.reclaimed += 1;
    }

    /// Device `w`'s `B`: its canonical copy with every record in flight folded.
    fn overlay(device: &Device) -> Result<Text, String> {
        let mut text = device.text.clone();
        fold(&mut text, device.writer, device.inflight.iter()).map_err(err)?;
        Ok(text)
    }

    /// Device `w` types `changes` as one record.
    fn record(
        &mut self,
        w: usize,
        mut text: Text,
        changes: Vec<Change>,
        at: u64,
    ) -> Result<(), String> {
        if changes.is_empty() {
            return Ok(());
        }
        let device = &mut self.devices[w];
        let placing = Placing {
            writer: device.writer,
            base: device.ord,
            pin: 0,
            seq: FOLD + device.inflight.len() as u64,
            own: true,
            names: false,
        };
        let clock = device.mint.clock;
        let edits = text
            .resolve(changes.clone(), &placing, &mut device.mint)
            .map_err(err)?;
        if let Some(cutter) = self
            .cutter
            .as_mut()
            .filter(|_| at.is_multiple_of(self.mode.sample))
        {
            cutter.authored.push(Authored {
                base: device.ord,
                writer: device.writer,
                inflight: device.inflight.iter().cloned().collect(),
                changes,
                clock,
                edits: edits_bytes(&edits),
                rendered: rendered(&text, self.rich)?,
            });
        }
        if edits.is_empty() {
            return Ok(());
        }
        let base = device.ord;
        device.inflight.push_back(Rec { base, edits });
        while self.devices[w].inflight.len() >= self.k {
            self.place(w)?;
        }
        Ok(())
    }

    /// Device `w` types transaction `at`'s `patches` as one record.
    fn author(&mut self, w: usize, at: u64, patches: &[Json]) -> Result<(), String> {
        if self.reclaims > 0 && (at + 1).is_multiple_of(self.reclaims) {
            self.reclaim(w);
        }
        let rich = self.rich;
        let text = Self::overlay(&self.devices[w])?;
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
        self.record(w, text, changes, at)
    }

    fn collects(&self, log: u64) -> bool {
        match self.mode.policy {
            Policy::Every => log.is_multiple_of(COLLECT),
            Policy::Seeded(seed) => mixed(seed, log).is_multiple_of(COLLECT),
            Policy::Never => false,
        }
    }

    /// Check an insert the head is about to place against the scan (g), off the placement work.
    fn check(&mut self, edit: &EditForm, placing: &Placing) -> Result<(), String> {
        let EditForm::Text(TextEdit::Insert { left, .. }) = edit else {
            return Ok(());
        };
        let order = &self.text.order;
        let before = order.reads();
        let frame = Frame::standing(order, placing.writer, &self.text.overrides, placing.pin)
            .map_err(err)?;
        let left = match left {
            Some(id) => Some(
                order
                    .locate(id)
                    .map_err(err)?
                    .ok_or("check: an origin the order does not hold")?,
            ),
            None => None,
        };
        let reads = order.reads();
        let placement = Integrate {
            order,
            frame: &frame,
            base: placing.base,
        }
        .place(left.as_ref())
        .map_err(err)?;
        let visits = order.reads() - reads;
        let (pred, scanned) = scan(order, &frame, placing.base, left.as_ref()).map_err(err)?;
        let checked = &mut self.checked;
        checked.indexed += 1;
        checked.parted += u64::from(pred != placement.pred);
        checked.framed += u64::from(!frame.identity());
        checked.visits += visits;
        checked.most = checked.most.max(visits);
        checked.scanned += scanned;
        checked.scanned_most = checked.scanned_most.max(scanned);
        checked.reads += order.reads() - before;
        Ok(())
    }

    /// The sequencer places device `w`'s oldest record at the head at the next ordinal; the
    /// head expires and collects in the same commit, then the device learns it.
    fn place(&mut self, w: usize) -> Result<(), String> {
        let Some(rec) = self.devices[w].inflight.pop_front() else {
            return Ok(());
        };
        let log = self.logged as u64 + 1;
        let ord = self.ord + 1;
        let writer = self.devices[w].writer;
        let placing = Placing {
            writer,
            base: rec.base,
            pin: 0,
            seq: ord,
            own: true,
            names: true,
        };
        if let Some(limit) = self.mode.void {
            let mut probe = self.text.clone();
            let mut op = 0u32;
            let mut fragments = 0usize;
            for edit in &rec.edits {
                fragments += probe.place(edit, &placing, &mut op).map_err(err)?.len();
            }
            if fragments > limit {
                self.voided += 1;
                let ord = self.ord;
                self.log(Entry {
                    writer: w,
                    author: writer,
                    rec,
                    ops: Vec::new(),
                    drops: Vec::new(),
                    ord,
                    voided: true,
                });
                return self.learn(w);
            }
        }
        let mut op = 0u32;
        let mut ops = Vec::new();
        for edit in &rec.edits {
            if self.mode.check {
                self.check(edit, &placing)?;
            }
            let reads = self.text.order.reads();
            for placed in self.text.place(edit, &placing, &mut op).map_err(err)? {
                ops.push(placed.op);
            }
            self.checked.work += self.text.order.reads() - reads;
        }
        self.ord = ord;
        let read = match self.mode.roots {
            Roots::Every => true,
            Roots::Batches => mixed(BATCHES, log).is_multiple_of(7),
            Roots::End => false,
        };
        if read {
            let root = self.text.root(&mut Hashes::default()).map_err(err)?;
            self.read.digest.bytes(&root);
            self.read.count += 1;
            self.read.last = Some(root);
            if mixed(BATCHES, log).is_multiple_of(7) {
                self.read.batches.push((log, root));
            }
        }
        let entry = self.log(Entry {
            writer: w,
            author: writer,
            rec,
            ops,
            drops: Vec::new(),
            ord,
            voided: false,
        });
        self.step(Step::Place(entry));
        let pin = self.devices[w]
            .inflight
            .iter()
            .map(|rec| rec.base)
            .fold(ord, u64::min);
        self.text.expire(writer, pin).map_err(err)?;
        self.step(Step::Expire(writer, pin));
        if self.collects(log) {
            self.collect(w, pin)?;
        }
        self.checked.own_most = self.checked.own_most.max(self.text.order.own.len() as u64);
        self.learn(w)?;
        self.advance(false)
    }

    /// Collection at the floor every device's pin holds (device `w`'s as its commit leaves it):
    /// the tombstones it has passed dropped at the head's ordinal, then the dropped runs it has
    /// passed purged at the head.
    fn collect(&mut self, w: usize, pin: u64) -> Result<(), String> {
        let floor = self
            .devices
            .iter()
            .enumerate()
            .map(|(at, device)| if at == w { pin } else { device.pin() })
            .min()
            .unwrap_or(u64::MAX);
        let mut held: Vec<Id> = Vec::new();
        for device in &self.devices {
            for rec in &device.inflight {
                for edit in &rec.edits {
                    match edit {
                        EditForm::Text(TextEdit::Insert { left, .. }) => {
                            held.extend(left.iter());
                        }
                        EditForm::Text(TextEdit::Delete(range)) => {
                            held.extend([range.first, range.last]);
                        }
                        _ => {}
                    }
                }
            }
        }
        let drops = drops(&self.text, floor, &held).map_err(err)?;
        if !drops.is_empty() {
            drop_runs(&mut self.text.order, &drops, self.ord).map_err(err)?;
            self.dropped += drops.len() as u64;
            let ord = self.ord;
            let entry = self.log(Entry {
                writer: DROP,
                author: Writer::replica("drop"),
                rec: Rec {
                    base: 0,
                    edits: Vec::new(),
                },
                ops: Vec::new(),
                drops,
                ord,
                voided: false,
            });
            self.step(Step::Drop(entry));
        }
        self.purged += purge(&mut self.text, floor).map_err(err)?;
        self.step(Step::Purge(floor));
        Ok(())
    }

    /// Device `w` applies every entry up to the head: its own by placing them, as the head did.
    /// The log keeps only what some device has yet to learn.
    fn learn(&mut self, w: usize) -> Result<(), String> {
        let device = &mut self.devices[w];
        while device.known < self.logged {
            let entry = &self.entries[device.known - self.first];
            let seq = entry.ord;
            if entry.voided {
            } else if entry.writer == DROP {
                drop_runs(&mut device.text.order, &entry.drops, seq).map_err(err)?;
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
                    for placed in device.text.place(edit, &placing, &mut op).map_err(err)? {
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
                    device.text.apply(op, tag, None).map_err(err)?;
                }
            }
            device.ord = device.ord.max(seq);
            device.known += 1;
        }
        let pin = device.pin();
        device.text.expire(device.writer, pin).map_err(err)?;
        let least = self
            .devices
            .iter()
            .map(|device| device.known)
            .min()
            .unwrap_or(self.logged);
        while self.first < least {
            self.entries.pop_front();
            self.first += 1;
        }
        Ok(())
    }

    /// Run the cuts pass as far as every device's ordinal allows, or to the end.
    fn advance(&mut self, finished: bool) -> Result<(), String> {
        let safe = self
            .devices
            .iter()
            .map(|device| device.ord)
            .min()
            .unwrap_or(self.ord);
        match &mut self.cutter {
            Some(cutter) => cutter.advance(safe, finished),
            None => Ok(()),
        }
    }

    /// Place every record still in flight, writer by writer in turn, then let every device learn
    /// and the cuts pass finish.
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
        self.advance(true)
    }
}

/// Fold `inflight` onto `text` at `FOLD` on, as their author `writer` placed them.
fn fold<'a>(
    text: &mut Text,
    writer: Writer,
    inflight: impl Iterator<Item = &'a Rec>,
) -> Result<(), sequence::Error> {
    for (at, rec) in inflight.enumerate() {
        let mut op = 0u32;
        for edit in &rec.edits {
            let placing = Placing {
                writer,
                base: rec.base,
                pin: 0,
                seq: FOLD + at as u64,
                own: true,
                names: false,
            };
            text.place(edit, &placing, &mut op)?;
        }
    }
    Ok(())
}

/// The tombstones the head may drop at `floor`, a run's rest at a time: none in a run that holds
/// an id a record in flight names (`held`).
fn drops(text: &Text, floor: u64, held: &[Id]) -> Result<Vec<(Id, u32)>, sequence::Error> {
    let order = &text.order;
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = order.find(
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
    )? {
        let spot = order
            .seek(found)?
            .ok_or_else(|| sequence::Error::mismatch("collect: a found run past the order"))?;
        let len = spot.run.len - spot.offset;
        out.push((spot.id(), len));
        at = found + u64::from(len);
    }
    Ok(out)
}

/// Drop `drops` at `seq`.
fn drop_runs(order: &mut Order, drops: &[(Id, u32)], seq: u64) -> Result<(), sequence::Error> {
    for (first, len) in drops {
        order.drop_run(first, *len, seq)?;
    }
    Ok(())
}

/// Purge every dropped run the floor and its `named` watermark have passed; answers how many.
fn purge(text: &mut Text, floor: u64) -> Result<u64, sequence::Error> {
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
        let Some(found) = order.find(
            at,
            order.total(),
            &|summary| summary.undropped < summary.total,
            &|run| {
                run.dropped.is_some_and(|dropped| dropped <= floor)
                    && run.named <= floor
                    && !held.iter().any(|id| run.offset(id).is_some())
            },
            true,
        )?
        else {
            break;
        };
        let spot = order
            .seek(found)?
            .ok_or_else(|| sequence::Error::mismatch("collect: a found run past the order"))?;
        let first = spot.id();
        let len = spot.run.len;
        text.order.purge(&first, len)?;
        purged += 1;
        at = found;
    }
    Ok(purged)
}

/// Apply one of the head's steps to `text`.
fn apply(text: &mut Text, step: &Step) -> Result<(), sequence::Error> {
    match step {
        Step::Place(entry) => {
            let mut op = 0u32;
            for edit in &entry.rec.edits {
                let placing = Placing {
                    writer: entry.author,
                    base: entry.rec.base,
                    pin: 0,
                    seq: entry.ord,
                    own: true,
                    names: true,
                };
                text.place(edit, &placing, &mut op)?;
            }
        }
        Step::Expire(writer, pin) => {
            text.expire(*writer, *pin)?;
        }
        Step::Drop(entry) => drop_runs(&mut text.order, &entry.drops, entry.ord)?,
        Step::Purge(floor) => {
            purge(text, *floor)?;
        }
        Step::Reclaim(old, fresh) => text.reclaim(*old, *fresh),
    }
    Ok(())
}

/// What the cuts pass counted: (a) folds from a cut equal to the head, (d) forked cuts whose
/// pages equal the head's, (b) records resolved on `B` from a cut as on their overlay.
#[derive(Default)]
#[expect(
    clippy::struct_field_names,
    reason = "the line's own keys, `cuts` and `cutsParted`, beside the other checks'"
)]
struct Cuts {
    cuts: u64,
    cuts_parted: u64,
    forks_parted: u64,
    overlays: u64,
    overlays_parted: u64,
}

/// The cuts pass: its own copy of the head replays the head's steps a commit behind every device,
/// so the records sampled at a base are all known when the boundary after that base's commit is
/// reached. It cuts at the empty head, at every `every`-th ordinal, at every sampled base and at
/// the end: it persists its head there into `store`, compares the text folded from the last cut's
/// pages (a, d), resolves the samples at that base (b), collects the pages no later cut reads and
/// opens the next fold from the cut. It holds the steps and samples not yet past, and one cut's
/// pages.
struct Cutter {
    rich: bool,
    every: u64,
    head: Text,
    store: Memory,
    hashes: Hashes,
    steps: VecDeque<Step>,
    authored: Vec<Authored>,
    fold: Option<Text>,
    /// The ordinal of the last place step replayed, and whether the boundary after its commit
    /// was decided.
    current: u64,
    decided: bool,
    out: Cuts,
}

impl Cutter {
    fn new(rich: bool, every: u64) -> Self {
        Self {
            rich,
            every,
            head: text(rich),
            store: Memory::new(),
            hashes: Hashes::default(),
            steps: VecDeque::new(),
            authored: Vec::new(),
            fold: None,
            current: 0,
            decided: false,
            out: Cuts::default(),
        }
    }

    /// Replay the steps whose boundary every device's ordinal (`safe`, the least) has passed, or
    /// every step when `finished`.
    fn advance(&mut self, safe: u64, finished: bool) -> Result<(), String> {
        while let Some(front) = self.steps.front() {
            let boundary = self.fold.is_none() || matches!(front, Step::Place(_));
            if boundary && !self.decided {
                if !finished && safe <= self.current {
                    return Ok(());
                }
                let current = self.current;
                if self.fold.is_none()
                    || current.is_multiple_of(self.every)
                    || self
                        .authored
                        .iter()
                        .any(|authored| authored.base == current)
                {
                    self.cut()?;
                }
                self.decided = true;
            }
            let Some(step) = self.steps.pop_front() else {
                break;
            };
            apply(&mut self.head, &step).map_err(err)?;
            if let Some(fold) = &mut self.fold {
                fold.reach(&self.store, |text| apply(text, &step))
                    .map_err(|error| format!("cut fold: {error}"))?;
            }
            if let Step::Place(entry) = &step {
                self.current = entry.ord;
                self.decided = false;
            }
        }
        if finished {
            self.cut()?;
        }
        Ok(())
    }

    fn cut(&mut self) -> Result<(), String> {
        let rich = self.rich;
        let ord = self.current;
        self.store.stamp(ord);
        let tops = self
            .head
            .persist(&mut self.store, &mut self.hashes)
            .map_err(err)?;
        let lists = self.head.lists();
        let root = self.head.root(&mut self.hashes).map_err(err)?;
        if let Some(mut fold) = self.fold.take() {
            self.out.cuts += 1;
            fold.view
                .read(&self.store)
                .map_err(|error| format!("cut view: {error}"))?;
            if let Some(rich) = &fold.rich {
                rich.view
                    .read(&self.store)
                    .map_err(|error| format!("cut marks: {error}"))?;
            }
            let folded = fold
                .reach(&self.store, |text| text.root(&mut Hashes::default()))
                .map_err(|error| format!("cut root: {error}"))?;
            if folded != root {
                self.out.cuts_parted += 1;
            }
            let mut layer = Layer {
                base: &self.store,
                own: Memory::new(),
            };
            layer.own.stamp(ord);
            let ftops = fold
                .persist(&mut layer, &mut Hashes::default())
                .map_err(|error| format!("cut persist: {error}"))?;
            if pages_digest(&layer, &ftops)? != pages_digest(&self.store, &tops)? {
                self.out.forks_parted += 1;
            }
        }
        self.store.collect(ord);
        let open = |store: &Memory| {
            Text::paged(
                0,
                store,
                &tops,
                Text::read_lists(&lists).map_err(|error| error.to_string())?,
                rich,
            )
            .map_err(err)
        };
        let mut kept = Vec::new();
        for authored in std::mem::take(&mut self.authored) {
            if authored.base > ord {
                kept.push(authored);
                continue;
            }
            if authored.base < ord {
                continue;
            }
            let mut b = open(&self.store)?;
            let edits = b
                .reach(&self.store, |text| {
                    fold(text, authored.writer, authored.inflight.iter())?;
                    let placing = Placing {
                        writer: authored.writer,
                        base: authored.base,
                        pin: 0,
                        seq: FOLD + authored.inflight.len() as u64,
                        own: true,
                        names: false,
                    };
                    let mut mint = Mint::new(authored.writer, authored.clock);
                    text.resolve(authored.changes.clone(), &placing, &mut mint)
                })
                .map_err(|error| format!("b resolve: {error}"))?;
            b.read(&self.store)
                .map_err(|error| format!("b read: {error}"))?;
            self.out.overlays += 1;
            if edits_bytes(&edits) != authored.edits || rendered(&b, rich)? != authored.rendered {
                self.out.overlays_parted += 1;
            }
        }
        self.authored = kept;
        self.fold = Some(open(&self.store)?);
        Ok(())
    }
}

/// A page store over another's pages: reads fall through to `base`, writes stay here.
struct Layer<'a> {
    base: &'a Memory,
    own: Memory,
}

impl Nodes for Layer<'_> {
    fn read(&self, key: &Key) -> Result<std::sync::Arc<Page>, sequence::Error> {
        self.own.read(key).or_else(|_| self.base.read(key))
    }

    fn write(&mut self, page: Page) -> Result<Key, sequence::Error> {
        self.own.write(page)
    }

    fn retire(&mut self, key: &Key) -> Result<(), sequence::Error> {
        self.own.retire(key)
    }
}

fn tops_keys(tops: &Tops) -> Vec<Key> {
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
    keys
}

fn pages_digest(store: &dyn Nodes, tops: &Tops) -> Result<u32, String> {
    let mut digest = Fnv(0x811c_9dc5);
    for page in pages(store, &tops_keys(tops))? {
        digest.bytes(&page.encode());
    }
    Ok(digest.0)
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

/// Replay the trace at `path` as `mode` says. With `hold`, the first device types its first
/// transaction and nothing more, its record in flight until the end, so its pin holds the floor
/// every collection reads.
fn run(
    path: &str,
    writers: usize,
    k: usize,
    mode: Mode,
    rich: bool,
    reclaims: u64,
    hold: bool,
) -> Result<Race, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let loaded: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let txns = loaded["txns"].as_array().ok_or("a trace's transactions")?;
    let mut race = Race::new(writers, k, mode, rich, reclaims);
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

/// The digest of the head's pages, persisted once at its ordinal.
fn persisted(text: &mut Text, ord: u64) -> Result<u32, String> {
    let mut store = Memory::new();
    store.stamp(ord);
    let tops = text
        .persist(&mut store, &mut Hashes::default())
        .map_err(|error| error.to_string())?;
    pages_digest(&store, &tops)
}

/// Replay the trace at `path` and answer its line; `rich` types it into a rich text, a device is
/// reclaimed every `reclaims` transactions (never at 0), and a record whose placement exceeds
/// `void` fragments is voided. Each replay's texts are dropped once its part of the line is read,
/// so one is held at a time.
#[expect(
    clippy::too_many_lines,
    reason = "one line of the race: the replays run one at a time, each read and let go in turn"
)]
pub(super) fn replay(
    path: &str,
    writers: usize,
    k: usize,
    rich: bool,
    reclaims: u64,
    void: Option<usize>,
) -> Result<Json, String> {
    let named = !path.contains("seed-");
    let mode = |roots, policy, sample, check| Mode {
        roots,
        policy,
        void,
        sample,
        every: if named { 1024 } else { 1 },
        check,
    };
    let started = Instant::now();
    let mut race = run(
        path,
        writers,
        k,
        mode(Roots::End, Policy::Every, if named { 256 } else { 1 }, true),
        rich,
        reclaims,
        false,
    )?;
    let ms = started.elapsed().as_secs_f64() * 1e3;
    let head = rendered(&race.text, rich)?;
    let last = race.text.root(&mut Hashes::default()).map_err(err)?;
    let root = hex(&last);
    let pages = persisted(&mut race.text, race.ord)?;
    let mut converged = 0;
    for device in &mut race.devices {
        let reached = hex(&device.text.root(&mut Hashes::default()).map_err(err)?);
        if rendered(&device.text, rich)? == head && reached == root {
            converged += 1;
        }
    }
    let mut text = Fnv::default();
    text.bytes(&head);
    let cuts = race
        .cutter
        .take()
        .map_or_else(Cuts::default, |cutter| cutter.out);
    let placed = race.tally.placements();
    let checked = &race.checked;
    let mut line = json!({
        "trace": path,
        "writers": writers,
        "k": k,
        "records": race.logged,
        "ordinals": race.ord,
        "ops": race.tally.ops,
        "digest": race.tally.digest.0,
        "opsDigest": race.tally.placed.0,
        "edits": race.tally.edits.0,
        "text": text.0,
        "root": root,
        "pages": pages,
        "parted": race.parted,
        "dropped": race.dropped,
        "purged": race.purged,
        "reclaimed": race.reclaimed,
        "voided": race.voided,
        "cuts": cuts.cuts,
        "cutsParted": cuts.cuts_parted,
        "forksParted": cuts.forks_parted,
        "overlays": cuts.overlays,
        "overlaysParted": cuts.overlays_parted,
        "indexed": checked.indexed,
        "indexParted": checked.parted,
        "framed": checked.framed,
        "visits": checked.visits,
        "visitsMost": checked.most,
        "scanned": checked.scanned,
        "scannedMost": checked.scanned_most,
        "ownMost": checked.own_most,
        "work": checked.work,
        "converged": format!("{converged}/{writers}"),
        "ms": ms,
    });
    drop(race);
    // A root read after every placement, at batch ends, or once at the end is one root: the view
    // projected over whatever changed since the last read.
    let every = run(
        path,
        writers,
        k,
        mode(Roots::Every, Policy::Every, 0, false),
        rich,
        reclaims,
        false,
    )?
    .read;
    let batches = run(
        path,
        writers,
        k,
        mode(Roots::Batches, Policy::Every, 0, false),
        rich,
        reclaims,
        false,
    )?
    .read;
    let mut drops_parted = 0u64;
    for policy in [Policy::Never, Policy::Seeded(0xd209)] {
        let other = run(
            path,
            writers,
            k,
            mode(Roots::End, policy, 0, false),
            rich,
            reclaims,
            false,
        )?;
        if other.tally.placements() != placed {
            drops_parted += 1;
        }
    }
    let sampled: std::collections::HashMap<u64, [u8; 32]> = every.batches.iter().copied().collect();
    let roots_parted = batches
        .batches
        .iter()
        .filter(|(log, root)| sampled.get(log) != Some(root))
        .count()
        + usize::from(every.last != Some(last));
    if let (Some(out), Json::Object(more)) = (
        line.as_object_mut(),
        json!({
            "roots": every.digest.0,
            "rootsRead": every.count + batches.count,
            "rootsParted": roots_parted,
            "dropsParted": drops_parted,
        }),
    ) {
        out.extend(more);
    }
    Ok(line)
}

/// A seeded xorshift, as `parity.rs` draws.
struct Random(u64);

impl Random {
    const fn next(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }
}

/// The summaries the head's order pages hold, and the bytes their `earliest` takes encoded:
/// the index the placement's descents prune by, which a summary holds as one more `u64`.
fn index(text: &mut Text) -> Result<(u64, u64), String> {
    let mut store = Memory::new();
    let tops = text
        .persist(&mut store, &mut Hashes::default())
        .map_err(err)?;
    let mut summaries = 0u64;
    let mut bytes = 0u64;
    let mut count = |summary: &sequence::v2::Summary| {
        let mut out = value::Writer::new();
        out.u64(summary.earliest.wrapping_add(1));
        summaries += 1;
        bytes += out.finish().len() as u64;
    };
    if let Some(top) = &tops.order {
        count(&top.summary);
    }
    let keys: Vec<Key> = tops.order.iter().map(|top| top.key.clone()).collect();
    for page in pages(&store, &keys)? {
        if let Page::Order(order) = &*page {
            if let sequence::v2::Body::Branch(children) = &order.body {
                for child in children {
                    count(&child.summary);
                }
            }
        }
    }
    Ok((summaries, bytes))
}

/// The same-origin generator: `k` devices learn a seed text, then each inserts right after its
/// end, every record's left origin the seed's last scalar; the records are placed in a seeded
/// order. `append`: every record stands on the seed's ordinal, so none knows another. `own`: each
/// device inserts twice, the second before its first. `mixed`: a device learns the head before
/// it types with even odds and a record in flight is placed after each with even odds, so each
/// placement passes a mix of known and unknown siblings. One line per `k`: the order-tree nodes
/// the most costly placement visited, beside `2 log2 k + 2`, the items the scan it replaced
/// compared, and the index's summaries and bytes.
#[expect(
    clippy::too_many_lines,
    reason = "the generator's draws and its line, which the TypeScript port mirrors step for step"
)]
pub(super) fn origin(ks: &[usize], kind: &str) -> Result<Vec<Json>, String> {
    let mut lines = Vec::new();
    for &k in ks {
        let mode = Mode {
            roots: Roots::End,
            policy: Policy::Every,
            void: None,
            sample: 0,
            every: 1,
            check: true,
        };
        let mut race = Race::new(k, usize::MAX, mode, false, 0);
        let seed = Race::overlay(&race.devices[0])?;
        race.record(
            0,
            seed,
            vec![Change::Insert {
                rank: 0,
                text: "ab".to_owned(),
            }],
            1,
        )?;
        race.place(0)?;
        for w in 0..k {
            race.learn(w)?;
        }
        race.checked = Checked::default();
        let mut random = Random(0x5eed + k as u64);
        let mut devices: Vec<usize> = (0..k).collect();
        for at in (1..devices.len()).rev() {
            let pick = usize::try_from(random.next() % (at as u64 + 1)).unwrap_or(0);
            devices.swap(at, pick);
        }
        let mut pending: Vec<usize> = Vec::new();
        for &w in &devices {
            if kind == "mixed" && random.next() % 2 == 0 {
                race.learn(w)?;
            }
            let texts: &[String] = &if kind == "own" {
                vec![format!("m{w}"), format!("n{w}")]
            } else {
                vec![format!("m{w}")]
            };
            for text in texts {
                let overlay = Race::overlay(&race.devices[w])?;
                race.record(
                    w,
                    overlay,
                    vec![Change::Insert {
                        rank: 2,
                        text: text.clone(),
                    }],
                    1,
                )?;
                pending.push(w);
            }
            if kind == "mixed" && random.next() % 2 == 0 && !pending.is_empty() {
                let pick = usize::try_from(random.next() % pending.len() as u64).unwrap_or(0);
                let w = pending.swap_remove(pick);
                race.place(w)?;
            }
        }
        for at in (1..pending.len()).rev() {
            let pick = usize::try_from(random.next() % (at as u64 + 1)).unwrap_or(0);
            pending.swap(at, pick);
        }
        for w in pending {
            race.place(w)?;
        }
        race.drain()?;
        let head = rendered(&race.text, false)?;
        let root = hex(&race.text.root(&mut Hashes::default()).map_err(err)?);
        let mut converged = 0;
        for device in &mut race.devices {
            let reached = hex(&device.text.root(&mut Hashes::default()).map_err(err)?);
            if rendered(&device.text, false)? == head && reached == root {
                converged += 1;
            }
        }
        let (summaries, bytes) = index(&mut race.text)?;
        let mut digest = Fnv::default();
        digest.bytes(&head);
        let bound =
            2.0 * f64::from(u32::try_from(k).map_err(|error| error.to_string())?).log2() + 2.0;
        let checked = &race.checked;
        lines.push(json!({
            "origin": kind,
            "k": k,
            "records": race.ord,
            "text": digest.0,
            "root": root,
            "indexed": checked.indexed,
            "indexParted": checked.parted,
            "framed": checked.framed,
            "visits": checked.visits,
            "visitsMost": checked.most,
            "bound": (bound * 1000.0).floor() / 1000.0,
            "scanned": checked.scanned,
            "scannedMost": checked.scanned_most,
            "ownMost": checked.own_most,
            "summaries": summaries,
            "indexBytes": bytes,
            "parted": race.parted,
            "converged": format!("{converged}/{k}"),
        }));
    }
    Ok(lines)
}

/// The trace at `path` typed by `writers` devices with `k` in flight while the first device holds
/// the floor: the records placed, and the order's descents the head and every
/// device took for them.
pub(super) fn held(path: &str, writers: usize, k: usize) -> Result<(u64, u64), String> {
    let mode = Mode {
        roots: Roots::End,
        policy: Policy::Every,
        void: None,
        sample: 0,
        every: 1,
        check: false,
    };
    let race = run(path, writers, k, mode, false, 0, true)?;
    let reads = race.text.order.reads()
        + race
            .devices
            .iter()
            .map(|device| device.text.order.reads())
            .sum::<u64>();
    Ok((race.logged as u64, reads))
}
