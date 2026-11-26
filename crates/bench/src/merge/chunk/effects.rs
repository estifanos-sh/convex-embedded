//! `chunk effects <case> [seeds]`: arch/p2p-h/lanes-records.md §E, the records3 harness's cases
//! against the real store (docs/spec/sync/peers.yaml, Effects). Each member is a store with a
//! session open; each call runs once on its author's store, its queuing commit writes its frame,
//! `send` stamps it, and the frames reach every other member over a mesh with delay (and a
//! partition until a heal), each member placing what arrived in one commit a round. The cases:
//!
//! - `inputs`, `late`, `heal`, `authz`: one view, no handler re-run, no write unplaced;
//! - `compare`: the frames' bytes, a keystroke's beside a plain record's, and the field rows';
//! - `clock`: no member orders a record it authors below one it placed, and a member whose clock
//!   runs an hour ahead moves no other member's `Date.now`;
//! - `retract`: every other member retracts one author's frames, and they hold one view, what
//!   every write but the author's left; then each closes, holding no cell;
//! - `reorder`: each link delivers an author's frames out of counter order, as two paths or a
//!   reconnect can, and every member still places each one and holds one view;
//! - `landed`: the deployment's answers land over one member's placed cells: a field it carries
//!   is released, one it does not stays over it, a row two members deleted stays deleted through
//!   the answer and the retraction of either delete, a write to a row the member did not hold
//!   shows over the row's first answer; and an insert a member placed that its author's verdict
//!   names the hosted id of shows once, whether the verdict or the row's answer lands first.
//!
//! One line a run, then a tally; a run whose view, re-runs or unplaced writes miss fails the gate.

#![expect(
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    reason = "a gate: its counts and draws stay far below 2^52, and one case reads as one function"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::FxHashMap;
use serde_json::json;
use storage::push::Frame;
use storage::{
    EmbeddedStore, MergeFieldDef, MergeFieldKind, RunEffects, RunFinish, RunPush, RunRoom,
    RunStart, RunWrite, StoreSchema, TableDef, TablePlacement,
};
use value::{Object, Value, Writer};

use super::world::Out;
use crate::fixture::minted;

pub(super) const DOCS: &str = "docs";
pub(super) const META: &str = "meta";
pub(super) const SUMS: &str = "sums";
const USERS: &str = "users";
const TITLE: &str = "title";
pub(super) const DOCUMENTS: u64 = 64;
const HOT: u64 = 1;
const ROUND_MS: f64 = 50.0;
const SKEW_MS: u64 = 200;
const POISON_MS: f64 = 3_600_000.0;

pub(super) fn fail(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(super) fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    pub(super) fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Workload {
    Plain,
    Hot,
    Text,
}

#[derive(Clone, Copy)]
pub(super) struct Config {
    pub(super) members: usize,
    pub(super) records: usize,
    pub(super) workload: Workload,
    pub(super) links: Links,
    pub(super) authz: bool,
    pub(super) poison: bool,
    pub(super) seed: u64,
}

/// How a link delivers: in order, in order with the mesh partitioned until the heal, or each
/// author's frames out of counter order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Links {
    Ordered,
    Partitioned,
    Reordered,
}

#[derive(Clone, Copy)]
pub(super) enum Call {
    Create {
        doc: u64,
        slug: i64,
    },
    Slug {
        doc: u64,
        slug: i64,
    },
    Touch {
        doc: u64,
    },
    Pin {
        doc: u64,
    },
    Like {
        doc: u64,
    },
    Del {
        doc: u64,
    },
    Count,
    Key,
    /// A new document holding a title, so a member placing its frame lands the field.
    Titled {
        doc: u64,
    },
    /// One more mark on the end of a document's title as this member holds it.
    Retitle {
        doc: u64,
    },
}

fn table(name: &str, text: bool) -> std::sync::Arc<TableDef> {
    std::sync::Arc::new(TableDef {
        name: name.to_owned(),
        placement: TablePlacement::Replicated,
        columns: Vec::new(),
        merge_fields: if text {
            vec![MergeFieldDef {
                field: TITLE.to_owned(),
                kind: MergeFieldKind::Text,
                optional: false,
                validator: None,
                shape: None,
                member: None,
            }]
        } else {
            Vec::new()
        },
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
    })
}

pub(super) fn schema(text: bool) -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            table(DOCS, text),
            table(META, false),
            table(SUMS, false),
            table(USERS, false),
        ],
    }
}

pub(super) fn id(table: &str, number: u64) -> String {
    minted(table, usize::try_from(number).unwrap_or(usize::MAX))
}

fn object(fields: &[(&str, Value)]) -> Object {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(*name, value.clone());
    }
    object
}

/// What one call did, as the gate counts it.
#[derive(Default)]
pub(super) struct Ran {
    handlers: u64,
    time: f64,
}

pub(super) struct Member {
    pub(super) me: u32,
    pub(super) store: EmbeddedStore,
    pub(super) random: Random,
    pub(super) skew: f64,
    /// The documents this member last knew of.
    pub(super) docs: BTreeSet<u64>,
    /// The hot document's title as this member last wrote it.
    pub(super) title: String,
    /// The greatest order this member has placed or given.
    pub(super) seen: (u64, u32, u64),
    pub(super) handlers: u64,
}

impl Member {
    pub(super) fn open(dir: &std::path::Path, me: u32, config: &Config) -> Out<Self> {
        let path = crate::fixture::fresh(dir, &format!("member-{me}"));
        let mut seed = [0_u8; 32];
        seed[..8].copy_from_slice(&(config.seed * 131 + u64::from(me)).to_le_bytes());
        let store = EmbeddedStore::open(
            &path,
            "",
            "unauthenticated",
            seed,
            crate::KEY,
            value::Time::ZERO,
        )
        .map_err(fail)?;
        store
            .migration()
            .prepare(&schema(config.workload == Workload::Text))
            .map_err(fail)?;
        store
            .deployment()
            .epoch_write(&storage::Epoch::Before)
            .map_err(fail)?;
        let mut random = Random(0x9e37_79b9 ^ (config.seed << 8) ^ u64::from(me + 1));
        let skew = random.below(2 * SKEW_MS + 1) as f64 - SKEW_MS as f64
            + if config.poison && me as usize == config.members - 1 {
                POISON_MS
            } else {
                0.0
            };
        Ok(Self {
            me,
            store,
            random,
            skew,
            docs: (1..=DOCUMENTS).collect(),
            title: String::new(),
            seen: (0, 0, 0),
            handlers: 0,
        })
    }

    pub(super) fn wall(&self, round: usize) -> f64 {
        1_000_000.0 + round as f64 * ROUND_MS + self.skew
    }

    pub(super) fn time(&self, round: usize) -> Out<()> {
        self.clock(self.wall(round))
    }

    fn clock(&self, wall: f64) -> Out<()> {
        self.store
            .clock()
            .write(value::Time::decode(wall, wall).ok_or("a time")?);
        Ok(())
    }

    fn start(&self, mutation_id: String) -> Out<f64> {
        let started = self
            .store
            .run()
            .start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id,
                    function: "docs:call".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: None,
                    declared: Vec::new(),
                }),
            })
            .map_err(fail)?;
        Ok(started.time)
    }

    fn read(
        &self,
        read: &mut BTreeMap<String, BTreeSet<String>>,
        table: &str,
        id: &str,
    ) -> Out<Option<Object>> {
        read.entry(table.to_owned())
            .or_default()
            .insert(id.to_owned());
        let Some(row) = self.store.run().read(table, id).map_err(fail)? else {
            return Ok(None);
        };
        match Value::decode(&row.row).map_err(fail)? {
            Value::Object(object) => Ok(Some(object)),
            _ => Err("a row that is no object".to_owned()),
        }
    }

    fn write(&self, write: &RunWrite, fields: Object) -> Out<()> {
        self.store
            .run()
            .write(
                write,
                RunRoom {
                    read: usize::MAX,
                    written: usize::MAX,
                },
                &Value::Object(fields).encode(),
            )
            .map(drop)
            .map_err(fail)
    }

    fn insert(&self, table: &str, number: u64, fields: Object) -> Out<()> {
        self.write(
            &RunWrite::Insert {
                table: table.to_owned(),
                id: id(table, number),
                root: true,
            },
            fields,
        )
    }

    fn patch(&self, table: &str, id: &str, fields: Object) -> Out<()> {
        self.write(
            &RunWrite::Patch {
                table: table.to_owned(),
                id: id.to_owned(),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            fields,
        )
    }

    fn finish(&self, read: BTreeMap<String, BTreeSet<String>>) -> Out<()> {
        self.store
            .run()
            .finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects {
                    read: read
                        .into_iter()
                        .map(|(table, ids)| (table, ids.into_iter().map(Arc::from).collect()))
                        .collect(),
                    ..RunEffects::default()
                },
                changes: false,
            })
            .map(drop)
            .map_err(fail)
    }

    /// The base every member forks from, written before its session opens: no frame of it.
    pub(super) fn base(&self, members: usize, authz: bool, text: bool) -> Out<()> {
        self.clock(1_000.0)?;
        self.start(format!("base-{}", self.me))?;
        for doc in 1..=DOCUMENTS {
            let mut fields = object(&[
                ("slug", Value::Float64(0.0)),
                ("updatedAt", Value::Float64(0.0)),
                ("pinned", Value::Boolean(false)),
            ]);
            if text {
                fields.insert(TITLE, Value::String(String::new()));
            }
            self.insert(DOCS, doc, fields)?;
            self.insert(
                META,
                doc,
                object(&[
                    ("documentId", Value::String(id(DOCS, doc))),
                    ("likes", Value::Float64(0.0)),
                ]),
            )?;
        }
        self.insert(SUMS, 1, object(&[("count", Value::Float64(0.0))]))?;
        for user in 0..members as u64 {
            if !authz || user == u64::from(self.me) {
                self.insert(
                    USERS,
                    user + 1,
                    object(&[("user", Value::Float64(user as f64))]),
                )?;
            }
        }
        self.finish(BTreeMap::new())
    }

    pub(super) fn pick(&mut self, workload: Workload, counter: u64) -> Call {
        let random = &mut self.random;
        match workload {
            Workload::Hot => {
                return match random.below(3) {
                    0 => Call::Touch { doc: HOT },
                    1 => Call::Like { doc: HOT },
                    _ => Call::Slug {
                        doc: HOT,
                        slug: random.below(1000).cast_signed(),
                    },
                };
            }
            Workload::Text if random.chance(50) => return Call::Key,
            Workload::Text | Workload::Plain => {}
        }
        let docs: Vec<u64> = self
            .docs
            .iter()
            .copied()
            .filter(|doc| *doc != HOT)
            .collect();
        let at = random.below(docs.len() as u64);
        let doc = docs
            .get(usize::try_from(at).unwrap_or_default())
            .copied()
            .unwrap_or(2);
        match random.below(100) {
            _ if docs.is_empty() => Call::Create {
                doc: ((u64::from(self.me) + 1) << 40) | (counter << 1),
                slug: 0,
            },
            0..12 => Call::Create {
                doc: ((u64::from(self.me) + 1) << 40) | (counter << 1),
                slug: random.below(1000).cast_signed(),
            },
            12..27 => Call::Slug {
                doc,
                slug: random.below(1000).cast_signed(),
            },
            27..42 => Call::Touch { doc },
            42..57 => Call::Pin { doc },
            57..80 => Call::Like { doc },
            80..88 => Call::Count,
            _ => Call::Del { doc },
        }
    }

    /// Runs `call` once on this member's store: its queuing commit writes the frame.
    pub(super) fn call(&mut self, call: Call, round: usize, counter: u64, authz: bool) -> Out<Ran> {
        self.time(round)?;
        let time = self.start(format!("m{}-{counter}", self.me))?;
        self.handlers += 1;
        let mut read = BTreeMap::new();
        let user = id(USERS, u64::from(self.me) + 1);
        let allowed = !authz || self.read(&mut read, USERS, &user)?.is_some();
        if allowed {
            self.handle(call, time, &mut read)?;
        }
        self.finish(read)?;
        Ok(Ran { handlers: 1, time })
    }

    fn handle(
        &mut self,
        call: Call,
        time: f64,
        read: &mut BTreeMap<String, BTreeSet<String>>,
    ) -> Out<()> {
        match call {
            Call::Create { doc, slug } => {
                self.insert(
                    DOCS,
                    doc,
                    object(&[
                        ("slug", Value::Float64(slug as f64)),
                        ("updatedAt", Value::Float64(time)),
                        ("pinned", Value::Boolean(false)),
                    ]),
                )?;
                self.insert(
                    META,
                    doc,
                    object(&[
                        ("documentId", Value::String(id(DOCS, doc))),
                        ("likes", Value::Float64(0.0)),
                    ]),
                )?;
                self.docs.insert(doc);
            }
            Call::Slug { doc, slug } => {
                let doc = id(DOCS, doc);
                if self.read(read, DOCS, &doc)?.is_some() {
                    self.patch(
                        DOCS,
                        &doc,
                        object(&[
                            ("slug", Value::Float64(slug as f64)),
                            ("updatedAt", Value::Float64(time)),
                        ]),
                    )?;
                }
            }
            Call::Touch { doc } => {
                let doc = id(DOCS, doc);
                if self.read(read, DOCS, &doc)?.is_some() {
                    self.patch(DOCS, &doc, object(&[("updatedAt", Value::Float64(time))]))?;
                }
            }
            Call::Pin { doc } => {
                let doc = id(DOCS, doc);
                if let Some(row) = self.read(read, DOCS, &doc)? {
                    let pinned = matches!(row.get("pinned"), Some(Value::Boolean(true)));
                    self.patch(DOCS, &doc, object(&[("pinned", Value::Boolean(!pinned))]))?;
                }
            }
            Call::Like { doc } => {
                let meta = id(META, doc);
                if let Some(row) = self.read(read, META, &meta)? {
                    let likes = match row.get("likes") {
                        Some(Value::Float64(likes)) => *likes,
                        _ => 0.0,
                    };
                    self.patch(
                        META,
                        &meta,
                        object(&[("likes", Value::Float64(likes + 1.0))]),
                    )?;
                }
            }
            Call::Count => {
                let sum = id(SUMS, 1);
                if let Some(row) = self.read(read, SUMS, &sum)? {
                    let count = match row.get("count") {
                        Some(Value::Float64(count)) => *count,
                        _ => 0.0,
                    };
                    self.patch(
                        SUMS,
                        &sum,
                        object(&[("count", Value::Float64(count + 1.0))]),
                    )?;
                }
            }
            Call::Del { doc } => {
                let (row, meta) = (id(DOCS, doc), id(META, doc));
                if self.read(read, DOCS, &row)?.is_some() {
                    for (table, id) in [(DOCS, row), (META, meta)] {
                        self.store
                            .run()
                            .write(
                                &RunWrite::Delete {
                                    table: table.to_owned(),
                                    id,
                                    root: true,
                                },
                                RunRoom {
                                    read: usize::MAX,
                                    written: usize::MAX,
                                },
                                &[],
                            )
                            .map_err(fail)?;
                    }
                }
                self.docs.remove(&doc);
            }
            Call::Titled { doc } => {
                self.insert(
                    DOCS,
                    doc,
                    object(&[
                        ("slug", Value::Float64(0.0)),
                        ("updatedAt", Value::Float64(time)),
                        ("pinned", Value::Boolean(false)),
                        (TITLE, Value::String("t".to_owned())),
                    ]),
                )?;
                self.docs.insert(doc);
            }
            Call::Retitle { doc } => {
                let doc = id(DOCS, doc);
                let title = self
                    .read(read, DOCS, &doc)?
                    .and_then(|row| match row.get(TITLE) {
                        Some(Value::String(title)) => Some(title.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                self.patch(
                    DOCS,
                    &doc,
                    object(&[
                        (TITLE, Value::String(format!("{title}k"))),
                        ("updatedAt", Value::Float64(time)),
                    ]),
                )?;
            }
            Call::Key => {
                let doc = id(DOCS, HOT);
                self.read(read, DOCS, &doc)?;
                let at = self.random.below(self.title.chars().count() as u64 + 1);
                let at = self
                    .title
                    .char_indices()
                    .nth(usize::try_from(at).unwrap_or_default())
                    .map_or(self.title.len(), |(at, _)| at);
                self.title.insert(at, 'k');
                self.patch(
                    DOCS,
                    &doc,
                    object(&[
                        (TITLE, Value::String(self.title.clone())),
                        ("updatedAt", Value::Float64(time)),
                    ]),
                )?;
            }
        }
        Ok(())
    }

    /// The member's own counter of the record it last queued.
    pub(super) fn queued(&self) -> Out<u64> {
        let vector = self.store.session().vector().map_err(fail)?;
        vector
            .iter()
            .find(|(author, _)| *author == self.me)
            .map(|(_, counter)| *counter)
            .ok_or_else(|| "the queuing commit wrote no frame".to_owned())
    }

    /// The plain rows the member shows, as one digest: every id any member wrote, its creation
    /// time and fields in name order.
    pub(super) fn view(&self, ids: &BTreeSet<(&'static str, u64)>) -> Out<u64> {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for (table, number) in ids {
            let image = self
                .store
                .doc()
                .image(table, &id(table, *number))
                .map_err(fail)?;
            let mut out = Writer::new();
            out.bytes(table.as_bytes());
            out.u64(*number);
            if let Some(Value::Object(image)) = image {
                let mut entries: Vec<(&str, &Value)> = image
                    .entries()
                    .map(|(name, value)| (&**name, value))
                    .collect();
                entries.sort_by(|left, right| left.0.cmp(right.0));
                for (name, value) in entries.into_iter().filter(|(name, _)| *name != TITLE) {
                    out.bytes(name.as_bytes());
                    out.bytes(&value.encode());
                }
            }
            for byte in out.finish() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        }
        Ok(hash)
    }
}

fn encoded(frame: &Frame) -> usize {
    let mut out = Writer::new();
    frame.encode(&mut out);
    out.finish().len()
}

/// What one run counted.
#[derive(Default)]
struct Tally {
    records: u64,
    handlers: u64,
    placed: u64,
    skipped: u64,
    won: u64,
    lost: u64,
    waiting: u64,
    unplaced: u64,
    foreign: u64,
    plain_frames: u64,
    plain_bytes: u64,
    key_frames: u64,
    key_bytes: u64,
    field_rows: u64,
    field_bytes: u64,
    digest_bytes: u64,
    held_rows: u64,
    held_bytes: u64,
    key_images: u64,
    inversions: u64,
    ahead_ms: f64,
    place_commits: u64,
}

struct Queued {
    ready: usize,
    seq: u64,
    to: usize,
    frame: std::rc::Rc<Frame>,
}

fn session(config: &Config, retract: bool) -> Out<serde_json::Value> {
    let dir = std::env::temp_dir().join(format!(
        "bench-effects-{}-{}-{}",
        config.members, config.records, config.seed
    ));
    let text = config.workload == Workload::Text;
    let mut members = Vec::new();
    for me in 0..config.members {
        let member = Member::open(&dir, u32::try_from(me).map_err(fail)?, config)?;
        member.base(config.members, config.authz, text)?;
        member.store.session().open(member.me).map_err(fail)?;
        members.push(member);
    }
    let mut ids: BTreeSet<(&'static str, u64)> = BTreeSet::new();
    for doc in 1..=DOCUMENTS {
        ids.insert((DOCS, doc));
        ids.insert((META, doc));
    }
    ids.insert((SUMS, 1));
    let mut random = Random(0x51ed_270b ^ (config.seed * 0x1000_0001 + config.members as u64));
    let heal = config.records / config.members;
    let mut links: FxHashMap<(usize, usize), usize> = FxHashMap::default();
    let mut queue: Vec<Queued> = Vec::new();
    let mut seq = 0_u64;
    let mut tally = Tally::default();
    let mut round = 0_usize;
    while tally.records < config.records as u64 || !queue.is_empty() {
        let (ready, kept): (Vec<Queued>, Vec<Queued>) = std::mem::take(&mut queue)
            .into_iter()
            .partition(|queued| queued.ready <= round);
        queue = kept;
        let mut arrived: Vec<Vec<(u64, std::rc::Rc<Frame>)>> = vec![Vec::new(); config.members];
        for queued in ready {
            if let Some(list) = arrived.get_mut(queued.to) {
                list.push((queued.seq, queued.frame));
            }
        }
        for (to, mut list) in arrived.into_iter().enumerate() {
            if list.is_empty() {
                continue;
            }
            list.sort_by_key(|(seq, _)| *seq);
            let frames: Vec<Frame> = list.iter().map(|(_, frame)| (**frame).clone()).collect();
            let member = members.get_mut(to).ok_or("a member")?;
            member.time(round)?;
            let placed = member
                .store
                .session()
                .place(&frames, &[], &[])
                .map_err(fail)?;
            for frame in &frames {
                member.seen = member.seen.max((frame.stamp, frame.author, frame.counter));
                for image in &frame.images {
                    match image {
                        storage::push::Image::Value { table, row_id, .. } if table == DOCS => {
                            if let Some(doc) = number(row_id) {
                                member.docs.insert(doc);
                            }
                        }
                        storage::push::Image::Deleted { table, row_id } if table == DOCS => {
                            if let Some(doc) = number(row_id) {
                                member.docs.remove(&doc);
                            }
                        }
                        _ => {}
                    }
                }
            }
            tally.placed += placed.frames as u64;
            tally.skipped += placed.skipped as u64;
            tally.won += placed.won as u64;
            tally.lost += placed.lost as u64;
            tally.waiting += placed.waiting as u64;
            tally.place_commits += u64::from(placed.commit.is_some());
        }
        for from in 0..config.members {
            if tally.records >= config.records as u64 || !random.chance(50) {
                continue;
            }
            let member = members.get_mut(from).ok_or("a member")?;
            let counter = tally.records + 1;
            let call = member.pick(config.workload, counter);
            if let Call::Create { doc, .. } = call {
                ids.insert((DOCS, doc));
                ids.insert((META, doc));
            }
            let ran = member.call(call, round, counter, config.authz)?;
            tally.records += 1;
            tally.handlers += ran.handlers;
            if !config.poison || from != config.members - 1 {
                tally.ahead_ms = tally.ahead_ms.max(ran.time - member.wall(round));
            }
            let queued = member.queued()?;
            let frame = member
                .store
                .session()
                .send(queued, None, &mut |_| [0; 64])
                .map_err(fail)?
                .ok_or("a queued frame that sends nothing")?;
            let order = (frame.stamp, frame.author, frame.counter);
            tally.inversions += u64::from(order <= member.seen);
            member.seen = member.seen.max(order);
            let bytes = encoded(&frame) as u64;
            if matches!(call, Call::Key) {
                tally.key_frames += 1;
                tally.key_bytes += bytes;
            } else {
                tally.plain_frames += 1;
                tally.plain_bytes += bytes;
            }
            for row in &frame.held {
                let mut out = Writer::new();
                row.encode(&mut out);
                tally.held_rows += 1;
                tally.held_bytes += out.finish().len() as u64;
            }
            if matches!(call, Call::Key) {
                for image in &frame.images {
                    let mut out = Writer::new();
                    image.encode(&mut out);
                    tally.key_images += out.finish().len() as u64;
                }
            }
            for row in &frame.fields {
                let mut out = Writer::new();
                row.encode(&mut out);
                tally.field_rows += 1;
                tally.digest_bytes += row.digest.len() as u64;
                tally.field_bytes += out.finish().len() as u64;
            }
            let frame = std::rc::Rc::new(frame);
            for to in 0..config.members {
                if to == from {
                    continue;
                }
                let mut ready = round + 1 + usize::try_from(random.below(3)).unwrap_or_default();
                if config.links == Links::Partitioned
                    && round < heal
                    && (from * 2 / config.members) != (to * 2 / config.members)
                {
                    ready = ready.max(heal);
                }
                if config.links != Links::Reordered {
                    let link = links.entry((from, to)).or_default();
                    ready = ready.max(*link);
                    *link = ready;
                }
                seq += 1;
                tally.foreign += 1;
                queue.push(Queued {
                    ready,
                    seq,
                    to,
                    frame: std::rc::Rc::clone(&frame),
                });
            }
        }
        round += 1;
    }
    let mut views = BTreeSet::new();
    for member in &members {
        views.insert(member.view(&ids)?);
        tally.unplaced += member.store.session().unplaced().map_err(fail)? as u64;
    }
    let mut retracted = json!(null);
    if retract {
        let author = 1_u32;
        let frames = members
            .first()
            .ok_or("a member")?
            .store
            .session()
            .vector()
            .map_err(fail)?;
        let last = frames
            .iter()
            .find(|(held, _)| *held == author)
            .map_or_default(|(_, counter)| *counter);
        let mut restored = 0_u64;
        for member in members.iter().filter(|member| member.me != author) {
            for counter in 1..=last {
                restored += u64::from(
                    member
                        .store
                        .session()
                        .retract(author, counter)
                        .map_err(fail)?
                        .is_some(),
                );
            }
        }
        let mut after = BTreeSet::new();
        let mut held = 0_usize;
        for member in members.iter().filter(|member| member.me != author) {
            after.insert(member.view(&ids)?);
            held += member.store.session().held(author).map_err(fail)?;
        }
        let mut cells = 0_usize;
        for member in &members {
            member.store.session().close().map_err(fail)?;
            cells += member.store.session().vector().map_err(fail)?.len()
                + usize::from(member.store.session().member().map_err(fail)?.is_some());
        }
        retracted = json!({
            "retractCommits": restored,
            "viewsAfterRetract": after.len(),
            "retractedCellsLeft": held,
            "sessionKeysAfterClose": cells,
        });
        if held != 0 || cells != 0 || after.len() != 1 {
            return Err(format!("retract: {retracted}"));
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    let per = |bytes: u64, frames: u64| {
        if frames == 0 {
            0.0
        } else {
            bytes as f64 / frames as f64
        }
    };
    Ok(json!({
        "members": config.members,
        "records": config.records,
        "workload": match config.workload {
            Workload::Plain => "plain",
            Workload::Hot => "hot",
            Workload::Text => "text",
        },
        "partition": config.links == Links::Partitioned,
        "authz": config.authz,
        "poison": config.poison,
        "reorder": config.links == Links::Reordered,
        "seed": config.seed,
        "views": views.len(),
        "reruns": tally.handlers - tally.records,
        "foreignFrames": tally.foreign,
        "placed": tally.placed,
        "skipped": tally.skipped,
        "waited": tally.waiting,
        "unplaced": tally.unplaced,
        "fieldsWon": tally.won,
        "fieldsLost": tally.lost,
        "placeCommits": tally.place_commits,
        "rounds": round,
        "plainFrameBytes": per(tally.plain_bytes, tally.plain_frames),
        "keyFrameBytes": per(tally.key_bytes, tally.key_frames),
        "fieldRowBytes": per(tally.field_bytes, tally.field_rows),
        "fieldRows": tally.field_rows,
        "digestBytesAFrame": per(tally.digest_bytes, tally.plain_frames + tally.key_frames),
        "heldRowBytes": per(tally.held_bytes, tally.held_rows),
        "heldRows": tally.held_rows,
        "keyImageBytes": per(tally.key_images, tally.key_frames),
        "inversions": tally.inversions,
        "dateNowAheadOfWallMs": tally.ahead_ms,
        "retracted": retracted,
    }))
}

pub(super) fn number(row_id: &str) -> Option<u64> {
    let digits = row_id.split('|').nth(1)?;
    u128::from_str_radix(digits.get(..32)?, 16)
        .ok()
        .and_then(|bits| u64::try_from(bits).ok())
}

pub(super) fn hosted(number: u64) -> String {
    crate::scale::store::convex_id(usize::try_from(number).unwrap_or(usize::MAX))
}

/// The deployment's answer of `rows`, each `(id, slug)`, under `subscription`, at `clock`.
pub(super) fn answer(
    subscription: &str,
    clock: i64,
    rows: &[(String, f64)],
) -> storage::RemotePageWrite {
    storage::RemotePageWrite {
        withheld: Vec::new(),
        subscription: subscription.to_owned(),
        members: storage::Membership::Whole(
            rows.iter()
                .map(|(id, _)| storage::RemoteMember {
                    table: DOCS.to_owned(),
                    server_document_id: id.clone(),
                })
                .collect(),
        ),
        projections: rows
            .iter()
            .map(|(id, slug)| storage::AuthoritativeRow {
                table: DOCS.to_owned(),
                local_document_id: None,
                server_document_id: id.clone(),
                plain_hash: format!("{clock}{slug}")
                    .repeat(64)
                    .chars()
                    .take(64)
                    .collect(),
                row: Some(Value::Object(object(&[
                    ("_id", Value::String(id.clone())),
                    ("_creationTime", Value::Float64(1.0)),
                    ("slug", Value::Float64(*slug)),
                ]))),
                logical_clock: Some(clock),
                received_time: clock,
            })
            .collect(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: clock,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    }
}

/// Author `author`'s frame `counter` at `stamp`: a slug written to each of `slugs`, each row
/// of `deletes` deleted, and `insert` inserted with its slug.
pub(super) fn authored(
    (author, counter, stamp): (u32, u64, u64),
    slugs: &[(&str, f64)],
    deletes: &[&str],
    insert: Option<(&str, f64)>,
) -> Frame {
    let value = |row_id: &str, slug: f64| storage::push::Image::Value {
        table: DOCS.to_owned(),
        row_id: row_id.to_owned(),
        value: Value::Object(object(&[("slug", Value::Float64(slug))])),
        collaborative: Vec::new(),
        creation_time: 2.0,
    };
    let mut images: Vec<_> = slugs.iter().map(|(row, slug)| value(row, *slug)).collect();
    images.extend(insert.map(|(row, slug)| value(row, slug)));
    images.extend(deletes.iter().map(|row| storage::push::Image::Deleted {
        table: DOCS.to_owned(),
        row_id: (*row).to_owned(),
    }));
    Frame {
        author,
        counter,
        stamp,
        needs: Vec::new(),
        inserts: insert
            .map(|(row, _)| storage::push::Insert {
                table: DOCS.to_owned(),
                local_id: row.to_owned(),
            })
            .into_iter()
            .collect(),
        fields: Vec::new(),
        held: Vec::new(),
        writer: None,
        images,
        unset: Vec::new(),
    }
}

/// docs/spec/sync/peers.yaml, Released: one member's placed cells under the deployment's
/// answers, each check a named count.
fn landed() -> Out<serde_json::Value> {
    let dir = std::env::temp_dir().join("bench-effects-landed");
    let config = Config {
        members: 1,
        records: 0,
        workload: Workload::Plain,
        links: Links::Ordered,
        authz: false,
        poison: false,
        seed: 1,
    };
    let member = Member::open(&dir, 0, &config)?;
    let store = &member.store;
    let ids: Vec<String> = (1..=7).map(hosted).collect();
    let [d1, d2, d3, d4, d5, d6, d7] = [0, 1, 2, 3, 4, 5, 6].map(|at| ids[at].as_str());
    let minted = id(DOCS, 6);
    let first = id(DOCS, 7);
    store
        .remote()
        .page()
        .write(answer(
            "docs",
            1,
            &[(d1, 0.0), (d2, 0.0), (d3, 0.0), (d4, 0.0)].map(|(id, slug)| (id.to_owned(), slug)),
        ))
        .map_err(fail)?;
    store.session().open(0).map_err(fail)?;
    store
        .session()
        .place(
            &[
                authored((1, 1, 1), &[(d1, 1.0)], &[], None),
                authored((1, 2, 2), &[(d2, 2.0)], &[], None),
                authored((1, 3, 3), &[], &[d3], None),
                authored((2, 1, 4), &[], &[d3], None),
                authored((2, 2, 5), &[(d5, 5.0)], &[], None),
                authored((1, 4, 6), &[], &[d4], None),
                authored((2, 3, 7), &[], &[], Some((&minted, 6.0))),
                authored((2, 4, 8), &[], &[], Some((&first, 7.0))),
            ],
            &[],
            &[],
        )
        .map_err(fail)?;
    store
        .session()
        .adopt(&[(DOCS.to_owned(), first.clone(), d7.to_owned())])
        .map_err(fail)?;
    store
        .remote()
        .page()
        .write(answer(
            "docs",
            2,
            &[
                (d1, 1.0),
                (d2, 0.0),
                (d3, 0.0),
                (d4, 0.0),
                (d5, 0.0),
                (d6, 6.0),
                (d7, 7.0),
            ]
            .map(|(id, slug)| (id.to_owned(), slug)),
        ))
        .map_err(fail)?;
    store
        .session()
        .adopt(&[(DOCS.to_owned(), minted.clone(), d6.to_owned())])
        .map_err(fail)?;
    let slug = |id: &str| -> Out<Option<f64>> {
        Ok(match store.doc().image(DOCS, id).map_err(fail)? {
            Some(Value::Object(row)) => match row.get("slug") {
                Some(Value::Float64(slug)) => Some(*slug),
                _ => Some(f64::NAN),
            },
            _ => None,
        })
    };
    let answered = json!({
        "releasedShows": slug(d1)?,
        "keptShows": slug(d2)?,
        "deletedTwiceShows": slug(d3)?,
        "deletedShows": slug(d4)?,
        "waitedShows": slug(d5)?,
    });
    store.session().retract(1, 3).map_err(fail)?;
    store.session().retract(1, 4).map_err(fail)?;
    let retracted = json!({
        "deletedTwiceShows": slug(d3)?,
        "deletedShows": slug(d4)?,
        "author1Cells": store.session().held(1).map_err(fail)?,
    });
    let twice = u64::from(slug(&minted)?.is_some() && slug(d6)?.is_some())
        + u64::from(slug(&first)?.is_some() && slug(d7)?.is_some());
    let shown = u64::from(slug(&minted)?.is_some() || slug(d6)?.is_some())
        + u64::from(slug(&first)?.is_some() || slug(d7)?.is_some());
    store.session().close().map_err(fail)?;
    let left = store.session().vector().map_err(fail)?.len()
        + usize::from(store.session().member().map_err(fail)?.is_some());
    std::fs::remove_dir_all(&dir).ok();
    let held = answered["releasedShows"] == 1.0
        && answered["keptShows"] == 2.0
        && answered["deletedTwiceShows"].is_null()
        && answered["deletedShows"].is_null()
        && answered["waitedShows"] == 5.0
        && retracted["deletedTwiceShows"].is_null()
        && retracted["deletedShows"] == 0.0
        && retracted["author1Cells"] == 1
        && twice == 0
        && shown == 2
        && left == 0;
    Ok(json!({
        "case": "landed",
        "held": held,
        "answered": answered,
        "retracted": retracted,
        "insertsShownTwice": twice,
        "insertsShown": shown,
        "sessionKeysAfterClose": left,
    }))
}

pub(super) fn run(arguments: &[String]) -> Out<()> {
    let case = arguments.first().map_or("compare", String::as_str);
    if case == "landed" {
        let line = landed()?;
        println!("{line}");
        return if line["held"] == true {
            Ok(())
        } else {
            Err("chunk effects landed: a check failed".to_owned())
        };
    }
    let seeds: u64 = arguments
        .get(1)
        .and_then(|seeds| seeds.parse().ok())
        .unwrap_or(1);
    let mut configs = Vec::new();
    let base = Config {
        members: 4,
        records: 1000,
        workload: Workload::Plain,
        links: Links::Ordered,
        authz: false,
        poison: false,
        seed: 1,
    };
    for seed in 1..=seeds {
        for members in [4, 8] {
            for records in [1000, 10_000] {
                let config = Config {
                    members,
                    records,
                    seed,
                    ..base
                };
                match case {
                    "inputs" | "retract" => configs.push(Config {
                        links: Links::Partitioned,
                        ..config
                    }),
                    "late" => {
                        for links in [Links::Ordered, Links::Partitioned] {
                            configs.push(Config { links, ..config });
                        }
                    }
                    "heal" => configs.push(Config {
                        workload: Workload::Hot,
                        links: Links::Partitioned,
                        ..config
                    }),
                    "reorder" => configs.push(Config {
                        links: Links::Reordered,
                        ..config
                    }),
                    "authz" => configs.push(Config {
                        authz: true,
                        ..config
                    }),
                    "compare" => {
                        for workload in [Workload::Plain, Workload::Text] {
                            configs.push(Config { workload, ..config });
                        }
                    }
                    "clock" => {
                        for poison in [false, true] {
                            configs.push(Config {
                                poison,
                                links: Links::Partitioned,
                                ..config
                            });
                        }
                    }
                    other => return Err(format!("chunk effects: no case {other}")),
                }
            }
        }
    }
    let mut failed = 0_usize;
    for config in &configs {
        let line = session(config, case == "retract")?;
        let red = line["views"] != 1
            || line["reruns"] != 0
            || line["unplaced"] != 0
            || line["inversions"] != 0
            || line["dateNowAheadOfWallMs"].as_f64().unwrap_or(f64::MAX) > 1000.0;
        failed += usize::from(red);
        println!("{line}");
    }
    println!(
        "{}",
        json!({ "case": case, "runs": configs.len(), "failed": failed })
    );
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("chunk effects {case}: {failed} failing runs"))
    }
}
