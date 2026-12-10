//! `link`: the link machine's own costs (docs/spec/sync/peers.yaml, Tree, Link), each member a
//! store with its session open and its machine (`remote::link::Links`), the links between them
//! carried in process: every byte a member sends is the far member's `received`, then the
//! sender's `writable`, until no member sends more.
//!
//! - `form <m> [dir]`: a session of `m` members forming a full mesh, each member linking to every
//!   one before it: the notes each heard, the tree's walks a note, the messages and bytes. The gate
//!   holds the walks a note heard at 8 and 64 members within 8 times the members' growth (16x).
//! - `waiting [dir]`: `w` frames of one author arriving over a link behind a frame of another
//!   author their barrier names, then that frame: the waiting frames a release tested an arrival,
//!   at w = 100 and 1,000, held within 2 at both.
//! - `lost [dir]`: a power cut took back author 1's sent frame, and its fresh writer's first frame
//!   reaches member 2 after it, numbered as the lost one and naming the writer it succeeds
//!   (docs/spec/sync/reclaim.yaml, Peered; `lean/Embedded/Cut.lean`, `place_equivocates`,
//!   `writer_unequivocal`): the row holds when member 2 places both and counts no equivocation.
//! - `fresh [dir]`: author 1 queues two records, opens again with its marker set, and queues two
//!   more under its fresh writer (docs/spec/sync/reclaim.yaml, Fresh): the row holds when the
//!   session's walk of the queue names each record by the frame its commit wrote, the retired
//!   writer's under its own draw (docs/spec/sync/peers.yaml, Stamp).
//! - `placed [dir]`: offline, author 3's frame writing a row's title beside a text row the member
//!   cannot file yet, then its plain-only frame writing the title again, and another author's
//!   plain-only frame (docs/spec/sync/peers.yaml, Placed; `lean/Embedded/Snapshot.lean`,
//!   `chained_iff`, `plain_at_once`, `alone_torn`): held when the second shows only once the
//!   first has and the other author's shows on arrival.
//! - `behind [dir]`: offline, author 3's frame 1 writing a row's title beside a text row the
//!   member cannot file yet, then its frame 2 writing the row's held set alone
//!   (docs/spec/sync/peers.yaml, Placed): held when frame 2's set record is placed only once
//!   frame 1 has, handed back then pending on its author's push.
//! - `slots`: a held field's session writers and the device's own retired ones taking indexes
//!   from the top of one space at 1,000 and 10,000 writers, one in three retired ones leaving
//!   (docs/spec/sync/peers.yaml, Indexed): each takes the highest index none holds, found in one
//!   run lookup where a top-down walk tests every index held above it.
//! - `spent`: a held field's own writers retiring at 100 and 1,000, each named by the field's
//!   dictionary and leaving once the field holds none of its records
//!   (docs/spec/sync/reclaim.yaml, Owners), with no frame of the field built and with one built
//!   under each: the writers the field keeps the index of, and the bytes its owners take in the
//!   head it stores. Held when none is kept unframed and every one framed
//!   (docs/spec/sync/peers.yaml, Indexed; `lean/Embedded/Cut.lean`, `framed_found`).
//! - `socket`: the relay's socket A closes and B is dialed, then A's close and open arrive again
//!   (docs/spec/sync/peers.yaml, Dialed): held when both are dropped as stale and B's own open
//!   opens it.
//! - `idle`: two endpoints linked in process, silent for an hour, then one losing its state and
//!   dialing again (docs/spec/sync/peers.yaml, Connection): held when the silent hour ends no link
//!   and the new link's open ends the old one.
//! - `stream [dir]`: a message of 1 MB and of 10 MB arriving in 64 KB reads, and the endpoint's
//!   relay owing them written 64 KB at a time: the bytes each buffer moved a message byte, held
//!   within 2 at both sizes.
//! - `hostile [dir]`: what a hostile member sends over its link: a signed frame stamped past
//!   2^53 - 1, a frame signed by another key, one frame replayed, messages whose list counts claim
//!   every byte left (flat, and 63 arrays deep), a removed device's frames with a note binding its
//!   author to another key, authors and notes no directory row names, a `rejected` and a note in
//!   another member's name it did not sign, verdicts on records the end holds no frame of, and
//!   item ids chosen to collide under `FxHash` (docs/spec/sync/peers.yaml, Bounded, Released,
//!   Tree). Held when each is refused or dropped writing nothing, a decode reserves within 4
//!   times the message (a value's lists one value a byte), the walks 100 messages cost and the
//!   bytes 1,000 unheld verdicts keep stay within 2x as they grow tenfold, an author's own
//!   `rejected` is kept with its signature, undecodable bytes refuse their link `contract`, chosen
//!   ids cost within 2x an id at 1,000 and 10,000, and a fresh link places the next honest
//!   frame.
#![expect(
    clippy::cast_precision_loss,
    reason = "a harness: its shares and ratios are reported, never exact"
)]
#![expect(
    clippy::use_debug,
    reason = "a harness: its report names the faults and clocks it saw"
)]

use std::path::Path;
use std::process::ExitCode;

use bench_trace::KEY;
use bench_trace::fixture::inputs::Inputs;
use remote::link::{Counts, Effect, Links};
use storage::{EmbeddedStore, StorageError, Turn};

type Key = [u8; 32];

struct Member {
    store: EmbeddedStore,
    links: Links,
}

fn failed(said: &str) -> StorageError {
    StorageError::Invariant(said.to_owned())
}

fn seed(me: u32) -> Result<seal::Seed, StorageError> {
    let mut bytes = vec![0_u8; 32];
    bytes[..4].copy_from_slice(&me.to_le_bytes());
    bytes[31] = 1;
    seal::Seed::take(bytes).ok_or_else(|| failed("a seed"))
}

/// A fresh store path under `dir`: the store and the files it keeps beside itself (its outbox
/// among them) live in a directory of their own, emptied whole, so a rerun opens a clean store.
fn cleared(dir: &Path, label: &str) -> Result<String, StorageError> {
    let home = dir.join(label);
    std::fs::remove_dir_all(&home).ok();
    std::fs::create_dir_all(&home).map_err(|error| failed(&error.to_string()))?;
    Ok(home.join("store").to_string_lossy().into_owned())
}

fn member(
    dir: &Path,
    label: &str,
    me: u32,
    signers: &[(u32, Key)],
) -> Result<Member, StorageError> {
    let path = cleared(dir, label)?;
    let inputs = Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        KEY,
        inputs.now,
    )?;
    store.migration().prepare(&storage::StoreSchema {
        hash: "0".repeat(64),
        tables: Vec::new(),
    })?;
    store.session().open(me)?;
    let mut links = Links::open(&store, me, seed(me)?, true)?;
    links.listed(signers.iter().copied().collect());
    links.effects().for_each(drop);
    Ok(Member { store, links })
}

/// The session's members, the far member of each member's link.
struct Session {
    members: Vec<Member>,
    keys: Vec<Key>,
    far: std::collections::BTreeMap<(usize, u32), usize>,
}

impl Session {
    fn open(dir: &Path, label: &str, m: usize) -> Result<Self, StorageError> {
        let mut signers = Vec::with_capacity(m);
        for me in 1..=m {
            let me = u32::try_from(me).map_err(|_| failed("members"))?;
            signers.push((me, seed(me)?.key()));
        }
        let mut members = Vec::with_capacity(m);
        for (me, _) in &signers {
            members.push(member(dir, &format!("{label}-{m}-{me}"), *me, &signers)?);
        }
        Ok(Self {
            members,
            keys: signers.iter().map(|(_, key)| *key).collect(),
            far: std::collections::BTreeMap::new(),
        })
    }

    /// Opens the link `id` between `a` and `b` at both ends.
    fn link(&mut self, id: u32, a: usize, b: usize) -> Result<(), StorageError> {
        self.far.insert((a, id), b);
        self.far.insert((b, id), a);
        for (near, far) in [(a, b), (b, a)] {
            let key = *self.keys.get(far).ok_or_else(|| failed("a key"))?;
            let at = self
                .members
                .get_mut(near)
                .ok_or_else(|| failed("a member"))?;
            at.links.opened(&at.store, id, key)?;
        }
        Ok(())
    }

    /// Carries every byte any member sends until none sends more.
    fn pump(&mut self) -> Result<(), StorageError> {
        loop {
            let mut moved = false;
            for near in 0..self.members.len() {
                let sends: Vec<(u32, Vec<u8>)> = match self.members.get_mut(near) {
                    Some(at) => at
                        .links
                        .effects()
                        .filter_map(|effect| match effect {
                            Effect::Send { link, bytes } => Some((link, bytes)),
                            _ => None,
                        })
                        .collect(),
                    None => Vec::new(),
                };
                for (link, bytes) in sends {
                    moved = true;
                    if let Some(far) = self.far.get(&(near, link)).copied()
                        && let Some(at) = self.members.get_mut(far)
                    {
                        at.links.received(&at.store, link, &bytes)?;
                    }
                    if let Some(at) = self.members.get_mut(near) {
                        at.links.writable(&at.store, link)?;
                    }
                }
            }
            if !moved {
                return Ok(());
            }
        }
    }

    fn counts(&self) -> Counts {
        let mut sum = Counts::default();
        for member in &self.members {
            let counts = member.links.counts;
            sum.heard += counts.heard;
            sum.tree_visits += counts.tree_visits;
            sum.messages += counts.messages;
            sum.bytes += counts.bytes;
            sum.notes += counts.notes;
            sum.notes_held += counts.notes_held;
        }
        sum
    }

    fn trees(&self) -> Vec<usize> {
        self.members
            .iter()
            .map(|member| member.links.tree().len())
            .collect()
    }
}

/// What one formation counted, a member's share.
struct Formed {
    m: usize,
    heard: f64,
    visits: f64,
    messages: f64,
    bytes: f64,
    a_note: f64,
    copies: f64,
}

fn form(dir: &Path, m: usize) -> Result<Formed, StorageError> {
    let mut session = Session::open(dir, "form", m)?;
    let mut id = 0_u32;
    for b in 1..m {
        for a in 0..b {
            id += 1;
            session.link(id, a, b)?;
            session.pump()?;
        }
    }
    let trees = session.trees();
    let edges: usize = trees.iter().sum();
    if m > 1 && edges != 2 * (m - 1) {
        return Err(failed("the members hold no one spanning tree"));
    }
    let counts = session.counts();
    let share = |total: u64| total as f64 / m as f64;
    Ok(Formed {
        m,
        heard: share(counts.heard),
        visits: share(counts.tree_visits),
        messages: share(counts.messages),
        bytes: share(counts.bytes),
        a_note: counts.tree_visits as f64 / counts.heard.max(1) as f64,
        copies: share(counts.notes_held),
    })
}

/// docs/spec/sync/peers.yaml, Link: a message of `length` bytes arriving in reads of `read`; the
/// bytes the link's buffer moved.
fn arrive(dir: &Path, length: usize, read: usize) -> Result<u64, StorageError> {
    let mut session = Session::open(dir, &format!("stream{length}"), 2)?;
    session.link(1, 0, 1)?;
    session.pump()?;
    let at = session
        .members
        .get_mut(1)
        .ok_or_else(|| failed("a member"))?;
    let before = at.links.counts.copied;
    let mut head = value::Writer::new();
    head.count(length);
    let mut message = head.finish();
    message.resize(message.len() + length, 0xff);
    for chunk in message.chunks(read) {
        at.links.received(&at.store, 1, chunk)?;
    }
    Ok(at.links.counts.copied - before)
}

/// The relay's outgoing buffer owing `length` bytes, its socket taking `write` at a time while
/// the endpoint queues more behind them; the bytes it moved.
fn owe(length: usize, chunk: usize) -> u64 {
    let mut owed = endpoint::Owed::default();
    let mut queued = 0;
    while queued < length {
        let next = chunk.min(length - queued);
        owed.extend(&vec![0x5a; next * 2]);
        queued += next * 2;
        let wrote = chunk.min(owed.owed().len());
        owed.wrote(wrote);
    }
    while !owed.owed().is_empty() {
        let wrote = chunk.min(owed.owed().len());
        owed.wrote(wrote);
    }
    owed.moved
}

/// docs/spec/sync/peers.yaml, Link: `author`'s empty frame `counter` at `stamp`, signed, with its
/// barrier, as a link carries it.
fn framed(
    author: u32,
    counter: u64,
    stamp: u64,
    past: Vec<(u32, Turn)>,
) -> Result<Vec<u8>, StorageError> {
    signed_by(author, author, counter, stamp, past)
}

/// `author`'s empty frame `counter` at `stamp`, signed by `signer`'s key.
fn signed_by(
    signer: u32,
    author: u32,
    counter: u64,
    stamp: u64,
    past: Vec<(u32, Turn)>,
) -> Result<Vec<u8>, StorageError> {
    let frame = storage::push::Frame {
        author,
        draw: 0,
        counter,
        push: counter,
        stamp,
        needs: Vec::new(),
        inserts: Vec::new(),
        fields: Vec::new(),
        held: Vec::new(),
        writer: None,
        succeeds: None,
        images: Vec::new(),
        unset: Vec::new(),
    };
    let mut bytes = value::Writer::new();
    frame.encode(&mut bytes);
    let signature = seed(signer)?.framed(&bytes.finish());
    Ok(remote::link::wire::Message::Frame {
        prior: (counter == 1).then_some(storage::Prior::First),
        signature,
        frame,
        past,
    }
    .encode())
}

/// `w` frames of author 3 arriving at member 2 behind author 4's first frame, then that frame;
/// the waiting frames tested while they arrived, and whether all placed.
fn wait(dir: &Path, w: u64) -> Result<(u64, bool), StorageError> {
    let mut session = Session::open(dir, &format!("waiting{w}"), 4)?;
    session.link(1, 0, 1)?;
    session.pump()?;
    let at = session
        .members
        .get_mut(1)
        .ok_or_else(|| failed("a member"))?;
    let before = at.links.counts.release_visits;
    for counter in 1..=w {
        let bytes = framed(3, counter, 10 + counter, vec![(4, Turn::new(0, 1))])?;
        at.links.received(&at.store, 1, &bytes)?;
    }
    let tested = at.links.counts.release_visits - before;
    let bytes = framed(4, 1, 1, Vec::new())?;
    at.links.received(&at.store, 1, &bytes)?;
    let placed = at
        .store
        .session()
        .vector()?
        .into_iter()
        .any(|(author, turn)| author == 3 && turn == Turn::new(0, w));
    Ok((tested, placed))
}

/// Author 1's first frame of writer `writer`, drawn `draw`, at `stamp`, signed, as a link
/// carries it.
fn written(
    (writer, draw): (u8, u64),
    succeeds: Option<u8>,
    stamp: u64,
) -> Result<Vec<u8>, StorageError> {
    let frame = storage::push::Frame {
        author: 1,
        draw,
        counter: 1,
        push: 0,
        stamp,
        needs: Vec::new(),
        inserts: Vec::new(),
        fields: Vec::new(),
        held: Vec::new(),
        writer: Some(vec![writer; sequence::WRITER]),
        succeeds: succeeds.map(|succeeds| vec![succeeds; sequence::WRITER]),
        images: Vec::new(),
        unset: Vec::new(),
    };
    let mut bytes = value::Writer::new();
    frame.encode(&mut bytes);
    let signature = seed(1)?.framed(&bytes.finish());
    Ok(remote::link::wire::Message::Frame {
        prior: Some(storage::Prior::First),
        signature,
        frame,
        past: Vec::new(),
    }
    .encode())
}

/// docs/spec/sync/reclaim.yaml, Peered: member 2 hears author 1's frame of writer 1, which a cut
/// then took back, and the fresh writer 2's first frame, stamped alike; the equivocations it
/// counted and the frames of author 1 it holds.
fn lost(dir: &Path) -> Result<bool, StorageError> {
    let mut session = Session::open(dir, "lost", 2)?;
    session.link(1, 0, 1)?;
    session.pump()?;
    let at = session
        .members
        .get_mut(1)
        .ok_or_else(|| failed("a member"))?;
    for bytes in [written((1, 0), None, 1)?, written((2, 1), Some(1), 1)?] {
        at.links.received(&at.store, 1, &bytes)?;
    }
    let equivocated = at.links.counts.equivocated;
    let successions = at.links.counts.successions;
    let held = at.store.session().frames(1, Turn::default())?.len();
    println!(
        "link lost: a fresh writer's first frame after a lost one: {equivocated} equivocated, {held} of author 1's frames held, {successions} succession placed (2 placed, 1 succession is the law)"
    );
    Ok(equivocated == 0 && held == 2 && successions == 1)
}

/// A store of one plain table, its session open as member 1, opened with `seed`.
fn plain(path: &str, seed: u8) -> Result<EmbeddedStore, StorageError> {
    let inputs = Inputs::open(path)?;
    let store = EmbeddedStore::open(path, "selector", "identity", [seed; 32], KEY, inputs.now)?;
    let mut schema = bench_trace::fixture::device::schema();
    for table in &mut schema.tables {
        let mut def = (**table).clone();
        def.merge_fields.clear();
        *table = std::sync::Arc::new(def);
    }
    store.migration().prepare(&schema)?;
    store.session().open(1)?;
    Ok(store)
}

/// Queues a record inserting row `at` of the one table.
fn insert(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    store.run().start(storage::RunStart {
        device: false,
        args: Some(value::Value::Object(value::Object::new())),
        call: None,
        push: Some(storage::RunPush {
            mutation_id: format!("insert{at}"),
            function: "notes:add".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    store.run().write(
        &storage::RunWrite::Insert {
            table: bench_trace::fixture::device::TABLE.to_owned(),
            id: bench_trace::fixture::minted(bench_trace::fixture::device::TABLE, at),
            root: true,
        },
        storage::RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        },
        &value::Value::Object(value::Object::new()).encode(),
    )?;
    store.run().finish(storage::RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: storage::RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// docs/spec/sync/reclaim.yaml, Fresh; docs/spec/sync/peers.yaml, Stamp: author 1 queues two
/// records under its writer, its marker set, and opens again, taking a fresh writer, under which
/// it queues two more; each queued record the walk of the queue names by a frame that is not the
/// one its commit wrote.
fn fresh(dir: &Path) -> Result<bool, StorageError> {
    let path = cleared(dir, "fresh")?;
    let store = plain(&path, 1)?;
    for at in 0..2 {
        insert(&store, at)?;
    }
    store.replica().arm()?;
    drop(store);
    let store = plain(&path, 2)?;
    for at in 2..4 {
        insert(&store, at)?;
    }
    let queue = store.remote().envelope();
    let (mut walked, mut misframed, mut cursor) = (0, 0, None);
    while let Some(queued) = queue.after(
        cursor
            .as_ref()
            .map(|(seq, id): &(i64, String)| (*seq, id.as_str())),
    )? {
        let push = queued.push;
        walked += 1;
        let turn = store.session().framed(push.commit_seq, push.counter)?;
        let own = store
            .session()
            .frame(1, turn)?
            .is_some_and(|frame| frame.push == push.counter && frame.inserts == push.inserts);
        misframed += usize::from(!own);
        cursor = Some((push.commit_seq, push.mutation_id));
    }
    let frames = store.session().frames(1, Turn::default())?.len();
    println!(
        "link fresh: {walked} queued records walked, {misframed} named by another record's frame, {frames} frames held (4 walked, 0 named by another's, 4 held is the law)"
    );
    Ok(walked == 4 && misframed == 0 && frames == 4)
}

/// A text row: its writer's byte, its counter and its frontier's `(writer, counter)` entries.
type Body = (u8, u64, Vec<(u8, u64)>);

/// A frame of `author` at `counter`, stamped `stamp`, writing the fixture's row: `plain` its plain fields, `body`
/// its field-log row of the text `body` (its writer, counter and frontier), inserting the row
/// where `insert`.
fn row_frame(
    (author, counter, stamp): (u32, u64, u64),
    insert: bool,
    plain: &[(&str, &str)],
    body: Option<Body>,
) -> storage::push::Frame {
    use bench_trace::fixture::device::{FIELD, TABLE};
    let row_id = bench_trace::fixture::minted(TABLE, 0);
    let mut value = value::Object::new();
    for (name, text) in plain {
        value.insert(*name, value::Value::String((*text).to_owned()));
    }
    let fields = body
        .map(|(writer, at, frontier)| {
            let row = sequence::fold::Row {
                writer: sequence::Writer([writer; sequence::WRITER]),
                counter: at,
                stamp: 0,
                frontier: sequence::fold::Frontier::new(
                    frontier
                        .into_iter()
                        .map(|(by, at)| (sequence::Writer([by; sequence::WRITER]), at))
                        .collect(),
                ),
                ops: Vec::new(),
            };
            storage::push::FieldRow {
                table: TABLE.to_owned(),
                row_id: row_id.clone(),
                field: FIELD.to_owned(),
                row: row.encode(),
                digest: String::new(),
                argument: None,
                expected: None,
            }
        })
        .into_iter()
        .collect();
    storage::push::Frame {
        author,
        draw: 0,
        counter,
        push: counter - 1,
        stamp,
        needs: Vec::new(),
        inserts: if insert {
            vec![storage::push::Insert {
                table: TABLE.to_owned(),
                local_id: row_id.clone(),
            }]
        } else {
            Vec::new()
        },
        fields,
        held: Vec::new(),
        writer: None,
        succeeds: None,
        images: if plain.is_empty() {
            Vec::new()
        } else {
            vec![storage::push::Image::Value {
                table: TABLE.to_owned(),
                row_id,
                value: value::Value::Object(value),
                collaborative: Vec::new(),
                creation_time: 1.0,
            }]
        },
        unset: Vec::new(),
    }
}

/// The fixture row's plain field `name` as member 2 shows it.
fn shown(store: &EmbeddedStore, name: &str) -> Result<Option<String>, StorageError> {
    use bench_trace::fixture::device::TABLE;
    let row_id = bench_trace::fixture::minted(TABLE, 0);
    Ok(match store.doc().image(TABLE, &row_id)? {
        Some(value::Value::Object(row)) => match row.get(name) {
            Some(value::Value::String(text)) => Some(text.clone()),
            _ => None,
        },
        _ => None,
    })
}

/// docs/spec/sync/peers.yaml, Placed (`lean/Embedded/Snapshot.lean`, `chained_iff`,
/// `placed_closed`, `plain_at_once`, `alone_torn`): offline, member 2 places author 4's insert
/// of the row with its text's row `(X, 1)`; author 3's frame 1 setting the title `one` beside a
/// text row naming `(X, 2)`, which the member lacks; author 3's frame 2 setting the title `two`
/// alone; author 5's plain-only frame setting `status`; then author 4's frame carrying `(X, 2)`.
/// Held when frame 2 shows only once frame 1 has, each step one state per writer, and author 5's
/// frame shows on arrival.
fn placed(dir: &Path) -> Result<bool, StorageError> {
    let path = cleared(dir, "placed")?;
    let inputs = Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", [2; 32], KEY, inputs.now)?;
    store
        .migration()
        .prepare(&bench_trace::fixture::device::schema())?;
    store.session().open(2)?;
    let mut counts = Vec::new();
    let mut place = |frame: storage::push::Frame| -> Result<(), StorageError> {
        let placed = store.session().place(&[frame], &[], &[])?;
        counts.push((placed.frames, placed.waits, placed.fields));
        Ok(())
    };
    place(row_frame(
        (4, 1, 1),
        true,
        &[("title", "zero")],
        Some((4, 1, Vec::new())),
    ))?;
    place(row_frame(
        (3, 1, 2),
        false,
        &[("title", "one")],
        Some((3, 1, vec![(4, 2)])),
    ))?;
    let first = shown(&store, "title")?;
    place(row_frame((3, 2, 3), false, &[("title", "two")], None))?;
    let second = shown(&store, "title")?;
    place(row_frame((5, 1, 4), false, &[("status", "five")], None))?;
    let at_once = shown(&store, "status")?;
    place(row_frame((4, 2, 5), false, &[], Some((4, 2, vec![(4, 1)]))))?;
    let last = shown(&store, "title")?;
    let torn = first.as_deref() == Some("one") || second.as_deref() == Some("two");
    println!(
        "link placed: title {first:?} after author 3's frame 1 waits on (X, 2), {second:?} after its plain-only frame 2 ({}), status {at_once:?} on author 5's plain-only frame's arrival, title {last:?} once (X, 2) lands; (frames, waits, field rows filed) a placement {counts:?} (\"zero\", \"zero\", \"five\", \"two\" is the law)",
        if torn {
            "torn: author 3's title shows while frame 1's text row waits"
        } else {
            "behind frame 1"
        }
    );
    Ok(first.as_deref() == Some("zero")
        && !torn
        && second.as_deref() == Some("zero")
        && at_once.as_deref() == Some("five")
        && last.as_deref() == Some("two"))
}

/// The fixture's schema with a set `tags` beside its text, a held field the frames of `behind`
/// write (docs/spec/fields/merge.yaml, Holds).
fn tagged() -> storage::StoreSchema {
    let mut schema = bench_trace::fixture::device::schema();
    for table in &mut schema.tables {
        let mut def = (**table).clone();
        def.merge_fields.push(storage::MergeFieldDef {
            field: TAGS.to_owned(),
            kind: storage::MergeFieldKind::Set,
            optional: true,
            validator: None,
            shape: None,
            member: None,
        });
        *table = std::sync::Arc::new(def);
    }
    schema
}

const TAGS: &str = "tags";

/// Author `author`'s frame `counter` at `stamp` writing the fixture row's `tags` to `tags` alone:
/// the record's rows as its writer keys them over the set the row's insert seeded and its frame
/// carries them.
fn tags_frame(
    (author, counter, stamp): (u32, u64, u64),
    tags: &[&str],
) -> Result<storage::push::Frame, StorageError> {
    use bench_trace::fixture::device::TABLE;
    let writer = sequence::Writer(
        [u8::try_from(author).map_err(|_| failed("an author"))?; sequence::WRITER],
    );
    let row_id = bench_trace::fixture::minted(TABLE, 0);
    let mut field = storage::held::Field::seed(
        &sequence::Kind::Set,
        Some(&value::Value::Array(Vec::new())),
        &storage::reference(TABLE, &row_id, TAGS),
    )?;
    field.name(Some(author))?;
    field.frame_as(
        sequence::chunk::rank::Rank::principal(&[]),
        Some(writer),
        stamp,
    );
    field.write_as(writer)?;
    let version = field.sequence();
    let written = value::Value::Array(
        tags.iter()
            .map(|tag| value::Value::String((*tag).to_owned()))
            .collect(),
    );
    let record = field
        .write(
            &written,
            version,
            (0, storage::held::Mutation::default()),
            &mut || Ok(true),
        )?
        .ok_or_else(|| failed("a set's record"))?;
    let rows = field
        .framed(record, author)?
        .ok_or_else(|| failed("a set's framed rows"))?;
    let mut frame = row_frame((author, counter, stamp), false, &[], None);
    frame.images.push(storage::push::Image::Value {
        table: TABLE.to_owned(),
        row_id,
        value: value::Value::Object(value::Object::new()),
        collaborative: Vec::new(),
        creation_time: 1.0,
    });
    frame.writer = Some(writer.0.to_vec());
    frame.held.push(storage::push::HeldWrite {
        image: 0,
        name: TAGS.to_owned(),
        counter: record,
        argument: None,
        rows,
    });
    Ok(frame)
}

/// The records of other members the fixture row's `tags` holds placed, by author, each held out
/// of the view until its writer's status answers (docs/spec/sync/peers.yaml, Released).
fn tags_placed(store: &EmbeddedStore) -> Result<Vec<u32>, StorageError> {
    use bench_trace::fixture::device::TABLE;
    let name = storage::reference(TABLE, &bench_trace::fixture::minted(TABLE, 0), TAGS);
    Ok(store
        .fields()
        .held(std::slice::from_ref(&name), |holds| {
            Ok(holds.fields.get(&name).map_or_else(Vec::new, |field| {
                field
                    .placed()
                    .into_iter()
                    .map(|(author, ..)| author)
                    .collect()
            }))
        })?
        .0)
}

/// docs/spec/sync/peers.yaml, Placed (`lean/Embedded/Snapshot.lean`, `chained_iff`,
/// `alone_torn`): offline, member 2 places author 4's insert of the row with its text's row
/// `(X, 1)` and its tags empty; author 3's frame 1 setting the title `one` beside a text row naming `(X, 2)`, which
/// the member lacks; author 3's frame 2 writing the row's held `tags` alone; then author 4's frame
/// carrying `(X, 2)`. Held when frame 2's record is placed in the tags only once frame 1 has, and
/// handed back then as pending on its author's push (Released). The record stays out of the view
/// until its writer's status answers, which no harness here gives, so the row is held by what the
/// field holds placed, not by what the row shows.
fn behind(dir: &Path) -> Result<bool, StorageError> {
    let path = cleared(dir, "behind")?;
    let inputs = Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", [2; 32], KEY, inputs.now)?;
    store.migration().prepare(&tagged())?;
    store.session().open(2)?;
    let mut counts = Vec::new();
    let mut place = |frame: storage::push::Frame| -> Result<(), StorageError> {
        let placed = store.session().place(&[frame], &[], &[])?;
        counts.push((placed.frames, placed.waits, placed.held.len()));
        Ok(())
    };
    let mut inserted = row_frame(
        (4, 1, 1),
        true,
        &[("title", "zero")],
        Some((4, 1, Vec::new())),
    );
    for image in &mut inserted.images {
        if let storage::push::Image::Value {
            value: value::Value::Object(row),
            ..
        } = image
        {
            row.insert(TAGS, value::Value::Array(Vec::new()));
        }
    }
    place(inserted)?;
    place(row_frame(
        (3, 1, 2),
        false,
        &[("title", "one")],
        Some((3, 1, vec![(4, 2)])),
    ))?;
    place(tags_frame((3, 2, 3), &["a"])?)?;
    let (title, tags) = (shown(&store, "title")?, tags_placed(&store)?);
    place(row_frame((4, 2, 5), false, &[], Some((4, 2, vec![(4, 1)]))))?;
    let (last, landed) = (shown(&store, "title")?, tags_placed(&store)?);
    let handed: Vec<usize> = counts.iter().map(|(_, _, held)| *held).collect();
    println!(
        "link behind: title {title:?}, tags placed by {tags:?} after author 3's frame 2 writes tags behind its frame 1 waiting on (X, 2) ({}); title {last:?}, tags placed by {landed:?} once (X, 2) lands; (frames, waits, held records handed) a placement {counts:?} (\"zero\", [], \"one\", [3], handed [0, 0, 0, 1] is the law)",
        if tags.is_empty() {
            "behind frame 1"
        } else {
            "ahead: frame 2's held record placed before frame 1"
        }
    );
    Ok(title.as_deref() == Some("zero")
        && tags.is_empty()
        && last.as_deref() == Some("one")
        && landed == [3]
        && handed == [0, 0, 0, 1])
}

/// docs/spec/sync/peers.yaml, Indexed: `n` writers taking indexes, member 2's later writers and
/// the device's retired ones in turn, every third retirement spending the oldest retired writer
/// so its index comes free; whether each took the highest index none held, and the indexes a
/// top-down walk would have tested.
fn slot(n: u64) -> Result<(bool, u64, usize), StorageError> {
    use storage::held::{Members, Owners};
    const TOP: u32 = u32::MAX - 1;
    let (mut members, mut owners) = (Members::default(), Owners::default());
    let mut held = std::collections::BTreeSet::new();
    let (mut highest, mut walked) = (true, 0_u64);
    for at in 0..n {
        let mut free = TOP;
        for index in held.range(..=TOP).rev() {
            if *index != free {
                break;
            }
            free -= 1;
            walked += 1;
        }
        let index = if at % 2 == 0 {
            let slot = members.slot((2, at), &mut owners)?;
            sequence::chunk::fold::DICTIONARY + slot
        } else {
            owners.writer = Some(sequence::Writer::replica(&format!("writer {at}")));
            let through = i64::try_from(at).unwrap_or(i64::MAX);
            let retired = owners
                .retire(None, through, through)?
                .ok_or_else(|| failed("no index left"))?;
            if at % 6 == 5
                && let Some(oldest) = owners.retired.first().map(|retired| retired.held)
            {
                owners.spend(&|place, _| place != 0);
                held.remove(&oldest);
            }
            retired.held
        };
        let own = sequence::chunk::fold::DICTIONARY + 2;
        highest &= index == if at == 0 { own } else { free };
        held.insert(index);
    }
    Ok((highest, walked, owners.taken().len()))
}

fn slots() -> Result<bool, StorageError> {
    let mut held = true;
    for n in [1_000, 10_000] {
        let (highest, walked, runs) = slot(n)?;
        println!(
            "link slots {n} writers: each the highest free {highest}, 1 run lookup a writer ({runs} runs held); a top-down walk tests {walked} indexes ({:.1} a writer)",
            walked as f64 / n as f64
        );
        held &= highest;
    }
    Ok(held)
}

/// `n` writers of the field retiring in turn, each under the dictionary's index, a frame built
/// under each where `framed`, then every one leaving: the writers the field keeps the index of,
/// and the bytes its owners encode.
fn spend(n: u32, framed: bool) -> Result<(usize, usize), StorageError> {
    let mut owners = storage::held::Owners::default();
    for at in 0..n {
        owners.writer = Some(sequence::Writer::replica(&format!("writer {at}")));
        if framed {
            owners.frame();
        }
        owners.retire(Some(at), i64::from(at), i64::from(at))?;
    }
    owners.spend(&|_, _| false);
    let mut bytes = value::Writer::new();
    owners.encode(&mut bytes);
    Ok((owners.spent.len(), bytes.finish().len()))
}

/// docs/spec/sync/peers.yaml, Dialed: the relay's socket A opens and closes, socket B is dialed,
/// then A's close and open arrive again. Held when B's wait outlives both and B's own open ends it.
fn socket() -> bool {
    use endpoint::{Config, Endpoint, Held, PROTOCOL, Protocol, Socket, Told, Url};
    let Some(url) = Url::decode("http://127.0.0.1:9/") else {
        return false;
    };
    let config = Config {
        protocol: Protocol {
            contract: "c".to_owned(),
            schema: "s".to_owned(),
        },
        relay: Some((url, None)),
        roots: None,
    };
    let Some(mut at) = Endpoint::new(&[7; 32], config) else {
        return false;
    };
    let now = std::time::Instant::now();
    let mut socket = Socket::new();
    let mut told = Told::default();
    socket.network(&mut at, true, &mut told);
    let Some(a) = told.dial.as_ref().map(|dial| dial.socket) else {
        return false;
    };
    socket.opened(&mut at, now, a, PROTOCOL, &mut told);
    socket.closed(&mut at, now, a, &mut told);
    let mut told = Told::default();
    socket.network(&mut at, true, &mut told);
    let Some(b) = told.dial.as_ref().map(|dial| dial.socket) else {
        return false;
    };
    let dialed = socket.held();
    socket.closed(&mut at, now, a, &mut told);
    let after_close = socket.held();
    socket.opened(&mut at, now, a, PROTOCOL, &mut told);
    let after_open = socket.held();
    socket.opened(&mut at, now, b, PROTOCOL, &mut told);
    let opened = socket.held();
    println!(
        "link socket B {dialed:?}: after A's stale close {after_close:?}, after A's stale open {after_open:?}, after B's open {opened:?}, {} stale dropped",
        socket.stale
    );
    dialed == (Held::Dialed { socket: b })
        && after_close == dialed
        && after_open == dialed
        && opened == (Held::Open { socket: b })
        && socket.stale == 2
}

/// Vendored endpoints in process, each at its address: every datagram one goes to is that
/// endpoint's `datagram`, delivered until none is in flight.
struct Wire {
    ends: Vec<(std::net::SocketAddr, endpoint::Endpoint)>,
    opened: Vec<(usize, endpoint::Link)>,
    ended: Vec<(usize, endpoint::Link, endpoint::Ended)>,
    turns: u64,
}

impl Wire {
    fn settle(&mut self, now: std::time::Instant) {
        let mut flight = Vec::new();
        loop {
            self.turns += 1;
            for (at, (from, end)) in self.ends.iter_mut().enumerate() {
                let from = *from;
                end.drive(now, &mut |to, bytes| {
                    flight.push((from, to, bytes.to_vec()));
                });
                for event in end.events() {
                    match event {
                        endpoint::Event::Opened { link, .. } => self.opened.push((at, link)),
                        endpoint::Event::Ended { link, ended } => {
                            self.ended.push((at, link, ended));
                        }
                        _ => {}
                    }
                }
            }
            if flight.is_empty() || self.turns > 1_000_000 {
                return;
            }
            for (from, to, bytes) in std::mem::take(&mut flight) {
                if let Some((_, end)) = self.ends.iter_mut().find(|(at, _)| *at == to) {
                    end.datagram(now, from, None, bytes::BytesMut::from(&bytes[..]));
                }
            }
        }
    }

    /// Runs every deadline the endpoints ask for up to `until`.
    fn run(&mut self, now: std::time::Instant, until: std::time::Instant) {
        self.settle(now);
        while let Some(due) = self.ends.iter().filter_map(|(_, end)| end.deadline()).min()
            && due <= until
            && self.turns <= 1_000_000
        {
            self.settle(due.max(now));
        }
    }
}

/// docs/spec/sync/peers.yaml, Connection: A dials B in process and the link stays silent for an
/// hour of the endpoints' own deadlines; then B's endpoint loses its state, opens again on the same
/// key and address and dials A. Held when the silent hour ends no link, and the new link's open
/// ends A's old one, whose probe B's new endpoint resets.
fn idle() -> bool {
    use endpoint::{Addr, Config, Endpoint, Protocol};
    let config = || Config {
        protocol: Protocol {
            contract: "c".to_owned(),
            schema: "s".to_owned(),
        },
        relay: None,
        roots: None,
    };
    let (a_at, b_at) = (
        std::net::SocketAddr::from(([10, 0, 0, 1], 1)),
        std::net::SocketAddr::from(([10, 0, 0, 2], 2)),
    );
    let (Some(mut a), Some(b)) = (
        Endpoint::new(&[7; 32], config()),
        Endpoint::new(&[8; 32], config()),
    ) else {
        return false;
    };
    let (a_key, b_key) = (a.key(), b.key());
    let start = std::time::Instant::now();
    let Some(link) = a.dial(
        start,
        &Addr {
            key: b_key,
            direct: vec![b_at],
            relay: false,
        },
    ) else {
        return false;
    };
    let mut wire = Wire {
        ends: vec![(a_at, a), (b_at, b)],
        opened: Vec::new(),
        ended: Vec::new(),
        turns: 0,
    };
    wire.run(start, start + std::time::Duration::from_secs(3_600));
    let opened = wire.opened.len();
    let silent = std::mem::take(&mut wire.ended);
    let restart = start + std::time::Duration::from_secs(3_601);
    let Some(b) = Endpoint::new(&[8; 32], config()) else {
        return false;
    };
    if let Some(end) = wire.ends.get_mut(1) {
        end.1 = b;
    }
    let redialed = wire.ends.get_mut(1).and_then(|(_, b)| {
        b.dial(
            restart,
            &Addr {
                key: a_key,
                direct: vec![a_at],
                relay: false,
            },
        )
    });
    wire.opened.clear();
    wire.run(restart, restart + std::time::Duration::from_secs(60));
    let reopened = wire.opened.len();
    let old = wire
        .ended
        .iter()
        .filter(|(at, ended, _)| *at == 0 && *ended == link)
        .map(|(_, _, why)| *why)
        .collect::<Vec<_>>();
    println!(
        "link idle: {opened} ends opened, an hour silent ended {silent:?}; B restarted and redialed {}: {reopened} ends opened, A's old link ended {old:?}, {} turns ([], 2, [Closed] is the law)",
        redialed.is_some(),
        wire.turns
    );
    opened == 2 && silent.is_empty() && reopened == 2 && old == [endpoint::Ended::Closed]
}

fn spent() -> Result<bool, StorageError> {
    let mut held = true;
    for n in [100, 1_000] {
        let (kept, bytes) = spend(n, false)?;
        let (framed, framed_bytes) = spend(n, true)?;
        println!(
            "link spent {n} writers retired: none framed {kept} indexes kept, owners {bytes} B; each framed {framed} kept, owners {framed_bytes} B"
        );
        held &= kept == 0 && framed == n as usize;
    }
    Ok(held)
}

fn waiting(dir: &Path) -> Result<bool, StorageError> {
    let mut held = true;
    for w in [100, 1000] {
        let (tested, placed) = wait(dir, w)?;
        let each = tested as f64 / w as f64;
        println!(
            "link waiting {w} frames behind one: {tested} tested ({each:.2} an arrival), all placed {placed}"
        );
        held &= placed && each <= 2.0;
    }
    Ok(held)
}

/// Member 2 of a fresh session of `m`, linked to member 1 over link 1, its effects drained.
fn hostile_session(dir: &Path, label: &str, m: usize) -> Result<Session, StorageError> {
    let mut session = Session::open(dir, &format!("hostile-{label}"), m)?;
    session.link(1, 0, 1)?;
    session.pump()?;
    for member in &mut session.members {
        member.links.effects().for_each(drop);
    }
    Ok(session)
}

fn second(session: &mut Session) -> Result<&mut Member, StorageError> {
    session.members.get_mut(1).ok_or_else(|| failed("a member"))
}

/// The faults member 2 refused or closed a link for since its effects were last drained.
fn faults(at: &mut Member) -> Vec<endpoint::peer::Fault> {
    at.links
        .effects()
        .filter_map(|effect| match effect {
            Effect::Link {
                event: endpoint::peer::Event::Fault(fault),
                ..
            } => Some(fault),
            _ => None,
        })
        .collect()
}

fn holds(at: &Member, author: u32) -> Result<bool, StorageError> {
    Ok(at
        .store
        .session()
        .vector()?
        .into_iter()
        .any(|(held, _)| held == author))
}

/// Whether member 2 still places member 1's next frame over a fresh link once the hostile one is
/// gone: a refused link ends that link, never the device's replication.
fn alive(session: &mut Session, id: u32, counter: u64) -> Result<bool, StorageError> {
    session.link(id, 0, 1)?;
    session.pump()?;
    let at = second(session)?;
    at.links
        .received(&at.store, id, &framed(1, counter, counter, Vec::new())?)?;
    Ok(at
        .store
        .session()
        .vector()?
        .contains(&(1, Turn::new(0, counter))))
}

/// docs/spec/sync/peers.yaml, Stamp and Bounded: a frame its author signed stamped past
/// 2^53 - 1 is refused `limit`, neither placed nor absorbed by the clock.
fn stamped(dir: &Path) -> Result<bool, StorageError> {
    let mut session = hostile_session(dir, "stamped", 2)?;
    let at = second(&mut session)?;
    let before = at.store.session().stamp()?;
    at.links
        .received(&at.store, 1, &framed(1, 1, sequence::SAFE + 1, Vec::new())?)?;
    let faulted = faults(at);
    let placed = holds(at, 1)?;
    let after = at.store.session().stamp()?;
    let alive = alive(&mut session, 2, 1)?;
    println!(
        "link hostile stamped: a signed frame stamped 2^53: refused {faulted:?}, placed {placed}, clock {before:?} -> {after:?} (its close note's stamp), replication after {alive} ([Oversize], false, below 2^53 - 1, true is the law)"
    );
    Ok(faulted == [endpoint::peer::Fault::Oversize]
        && !placed
        && after.is_some_and(|stamp| stamp < sequence::SAFE)
        && alive)
}

/// docs/spec/sync/peers.yaml, Signed and Link: a frame signed by another member's key is refused
/// `identity` and placed nowhere; a frame replayed over its link is placed once and refuses
/// nothing.
fn forged(dir: &Path) -> Result<bool, StorageError> {
    let mut session = hostile_session(dir, "forged", 3)?;
    let at = second(&mut session)?;
    at.links
        .received(&at.store, 1, &signed_by(3, 1, 1, 1, Vec::new())?)?;
    let refused = faults(at);
    let placed = holds(at, 1)?;
    let alive = alive(&mut session, 2, 1)?;
    let at = second(&mut session)?;
    let bytes = framed(1, 2, 2, Vec::new())?;
    for _ in 0..3 {
        at.links.received(&at.store, 2, &bytes)?;
    }
    let replayed = faults(at);
    let frames = at.store.session().frames(1, Turn::default())?.len();
    println!(
        "link hostile forged: another key's signature refused {refused:?}, placed {placed}, replication after {alive}; one frame thrice: refused {replayed:?}, {frames} of author 1's held ([Forged], false, true; [], 2 is the law)"
    );
    Ok(refused == [endpoint::peer::Fault::Forged]
        && !placed
        && alive
        && replayed.is_empty()
        && frames == 2)
}

/// A message whose counts each claim every byte left: the bytes member 2's decode reserved, peak
/// over the message's length (docs/spec/principles.yaml, Cost).
fn reserved(at: &mut Member, link: u32, message: &[u8]) -> Result<(u64, bool), StorageError> {
    let (usage, outcome) =
        bench_trace::HEAP.measure(|| at.links.received(&at.store, link, message));
    outcome?;
    let garbled = faults(at) == [endpoint::peer::Fault::Garbled];
    Ok((usage.peak, garbled))
}

/// `body` framed as a stream carries it: its length, then its bytes.
fn streamed(body: &[u8]) -> Vec<u8> {
    let mut out = value::Writer::new();
    out.count(body.len());
    out.raw(body);
    out.finish()
}

/// A garbled message whose lists claim every byte left,
/// flat (a `keys` of `length` records) and nested (a frame whose field row's expected value is
/// arrays 63 deep, each claiming every byte left), closes its link, and what its decode reserved
/// stays within a few times the message, a value's lists within one value a byte, never each
/// claimed count times its items' size (docs/spec/sync/peers.yaml, Bounded).
fn amplified(dir: &Path) -> Result<bool, StorageError> {
    let length = MB;
    let mut session = hostile_session(dir, "amplified", 2)?;
    let at = second(&mut session)?;
    let mut keys = value::Writer::new();
    keys.u64(13);
    keys.count(length);
    let mut keys = keys.finish();
    keys.resize(keys.len() + length, 0xff);
    let keys = streamed(&keys);
    let (flat, flat_closed) = reserved(at, 1, &keys)?;
    let alive_flat = alive(&mut session, 2, 1)?;
    let at = second(&mut session)?;
    let mut nested = value::Writer::new();
    nested.u64(1);
    nested.byte(0);
    nested.raw(&[0; 64]);
    nested.u32(1);
    for _ in 0..4 {
        nested.u64(2);
    }
    nested.count(0);
    nested.count(0);
    nested.count(1);
    nested.str("notes");
    nested.id("row");
    nested.str("body");
    nested.bytes(&[]);
    nested.str("");
    nested.bool(false);
    nested.bool(true);
    for _ in 0..63 {
        nested.byte(value::Tag::ARRAY);
        nested.count(length);
    }
    let mut nested = nested.finish();
    nested.resize(nested.len() + length + 64 * 10, 0xff);
    let nested = streamed(&nested);
    let (deep, deep_closed) = reserved(at, 2, &nested)?;
    let alive_deep = alive(&mut session, 3, 2)?;
    let flat_share = flat as f64 / keys.len() as f64;
    let deep_share = deep as f64 / nested.len() as f64;
    let value = size_of::<value::Value>() as f64;
    println!(
        "link hostile amplified {} MB: keys claiming every byte reserved peak {flat} B ({flat_share:.1} a message byte), closed {flat_closed}; arrays 63 deep peak {deep} B ({deep_share:.1} a byte), closed {deep_closed}; replication after {alive_flat}, {alive_deep} (keys within 4 a byte, arrays within one {value} B value and 4 a byte, closed, true is the law)",
        length / MB
    );
    Ok(flat_share <= 4.0
        && deep_share <= value + 4.0
        && flat_closed
        && deep_closed
        && alive_flat
        && alive_deep)
}

/// docs/spec/sync/peers.yaml, Members: member 3's device the account log removed; a note naming
/// its author under member 1's key, then its own signed frame: none of its frames is placed, and
/// the frame counts as exiled.
fn exiled(dir: &Path) -> Result<bool, StorageError> {
    let mut session = hostile_session(dir, "exiled", 3)?;
    let removed = *session.keys.get(2).ok_or_else(|| failed("a key"))?;
    let (near, far) = (
        *session.keys.first().ok_or_else(|| failed("a key"))?,
        *session.keys.get(1).ok_or_else(|| failed("a key"))?,
    );
    let at = second(&mut session)?;
    at.links.removed(&at.store, removed)?;
    at.links.effects().for_each(drop);
    let before = at.links.counts.exiled;
    at.links
        .received(&at.store, 1, &framed(3, 1, 1, Vec::new())?)?;
    let bare = holds(at, 3)?;
    let mut note = remote::link::wire::Note {
        from: near,
        author: 3,
        to: far,
        generation: 1 << 40,
        open: true,
        signature: [0; 64],
    };
    note.signature = seed(1)?.said(&note.statement());
    at.links.received(
        &at.store,
        1,
        &remote::link::wire::Message::Note(note).encode(),
    )?;
    at.links
        .received(&at.store, 1, &framed(3, 2, 2, Vec::new())?)?;
    let noted = holds(at, 3)?;
    let exiled = at.links.counts.exiled - before;
    println!(
        "link hostile exiled: a removed device's frame placed {bare}; after a note binding its author to another key placed {noted}; {exiled} exiled (false, false, 2 is the law)"
    );
    Ok(!bare && !noted && exiled == 2)
}

/// docs/spec/sync/peers.yaml, Members and Tree: `n` authors and `n` links no directory row
/// names, then 100 `holds` of one more each: the tree walks the 100 cost, and the notes taken.
fn strangers(dir: &Path, n: u32) -> Result<(u64, u64), StorageError> {
    let mut session = hostile_session(dir, &format!("strangers{n}"), 2)?;
    let at = second(&mut session)?;
    let pairs: Vec<(u32, Turn)> = (0..n).map(|at| (1_000 + at, Turn::new(0, 1))).collect();
    at.links.received(
        &at.store,
        1,
        &remote::link::wire::Message::Holds(pairs).encode(),
    )?;
    let heard = at.links.counts.heard;
    for stranger in 0..n {
        let mut from = [7_u8; 32];
        from[..4].copy_from_slice(&stranger.to_le_bytes());
        let note = remote::link::wire::Message::Note(remote::link::wire::Note {
            from,
            author: 1_000 + stranger,
            to: [9; 32],
            generation: 1,
            open: true,
            signature: [0; 64],
        });
        at.links.received(&at.store, 1, &note.encode())?;
    }
    let heard = at.links.counts.heard - heard;
    let before = at.links.counts.tree_visits;
    for more in 0..100 {
        let holds = remote::link::wire::Message::Holds(vec![(500 + more, Turn::new(0, 1))]);
        at.links.received(&at.store, 1, &holds.encode())?;
    }
    Ok((at.links.counts.tree_visits - before, heard))
}

fn crowded(dir: &Path) -> Result<bool, StorageError> {
    let (small, small_heard) = strangers(dir, 1_000)?;
    let (large, large_heard) = strangers(dir, 10_000)?;
    let ratio = large as f64 / small.max(1) as f64;
    println!(
        "link hostile strangers: 100 holds after 1,000 unlisted authors walked {small}, after 10,000 {large} ({ratio:.2}x); notes of unlisted keys taken {small_heard}, {large_heard} (within 2x, none taken is the law)"
    );
    Ok(ratio <= 2.0 && small_heard == 0 && large_heard == 0)
}

/// Whether member 2 holds `author`'s record `counter` rejected.
fn rejected(at: &Member, author: u32, counter: u64) -> Result<bool, StorageError> {
    let Some(frame) = at.store.session().frame(author, Turn::new(0, counter))? else {
        return Ok(false);
    };
    Ok(matches!(
        at.store.session().verdict(&frame)?,
        Some(storage::Decided::Rejected(_))
    ))
}

/// A verdict naming `author`'s record `counter` rejected, signed by `signer`'s key.
fn verdict(signer: u32, author: u32, counter: u64) -> Result<Vec<u8>, StorageError> {
    let counter = Turn::new(0, counter);
    let vouch = seed(signer)?.said(&remote::link::wire::Verdict::statement(author, counter));
    Ok(
        remote::link::wire::Message::Verdict(remote::link::wire::Verdict {
            author,
            counter,
            rejected: true,
            inserts: Vec::new(),
            proof: Some(remote::link::wire::Proof::Signed(vouch)),
        })
        .encode(),
    )
}

/// docs/spec/sync/peers.yaml, Released and Bounded: member 1 relays a verdict naming author 3's
/// placed record rejected that member 1 signed, not author 3: refused `identity`, the record
/// kept. Then `n` verdicts author 3 signed on its records member 2 holds no frame of, over a
/// fresh link: the bytes member 2 keeps of them. Then author 3's own on its placed record,
/// which member 2 takes and keeps beside the frame, its signature with it.
fn relayed(
    dir: &Path,
    n: u64,
) -> Result<(bool, Vec<endpoint::peer::Fault>, i64, bool), StorageError> {
    let mut session = hostile_session(dir, &format!("verdicts{n}"), 3)?;
    let at = second(&mut session)?;
    at.links
        .received(&at.store, 1, &framed(3, 1, 1, Vec::new())?)?;
    faults(at);
    at.links.received(&at.store, 1, &verdict(1, 3, 1)?)?;
    let refused = faults(at);
    let kept = rejected(at, 3, 1)?;
    session.link(2, 0, 1)?;
    session.pump()?;
    let at = second(&mut session)?;
    let unheld: Vec<Vec<u8>> = (0..n)
        .map(|counter| verdict(3, 3, 1_000 + counter))
        .collect::<Result<_, _>>()?;
    let (usage, outcome) = bench_trace::HEAP.measure(|| -> Result<(), StorageError> {
        for bytes in &unheld {
            at.links.received(&at.store, 2, bytes)?;
            at.links.effects().for_each(drop);
        }
        Ok(())
    });
    outcome?;
    at.links.received(&at.store, 2, &verdict(3, 3, 1)?)?;
    let vouched = rejected(at, 3, 1)?
        && at
            .store
            .session()
            .frame(3, Turn::new(0, 1))?
            .map(|frame| at.store.session().verdict(&frame))
            .transpose()?
            .flatten()
            .is_some_and(|decided| matches!(decided, storage::Decided::Rejected(Some(_))));
    Ok((kept, refused, usage.live, vouched))
}

fn verdicts(dir: &Path) -> Result<bool, StorageError> {
    let (kept, refused, small, vouched) = relayed(dir, 1_000)?;
    let (_, _, large, _) = relayed(dir, 10_000)?;
    let ratio = large as f64 / small.max(1) as f64;
    println!(
        "link hostile verdicts: a relayer's `rejected` on author 3's placed record retracted it {kept}, refused {refused:?}; author 3's verdicts on unheld records kept {small} B after 1,000, {large} B after 10,000 ({ratio:.2}x); its own on its placed record taken with its signature {vouched} (false, [Forged], within 2x, true is the law)"
    );
    Ok(!kept && refused == [endpoint::peer::Fault::Forged] && ratio <= 2.0 && vouched)
}

/// Member 3's note of its link to member 2 at `generation`, signed by `signer`'s key.
fn third(
    session: &Session,
    signer: u32,
    generation: u64,
    open: bool,
) -> Result<Vec<u8>, StorageError> {
    let mut note = remote::link::wire::Note {
        from: *session.keys.get(2).ok_or_else(|| failed("a key"))?,
        author: 3,
        to: *session.keys.get(1).ok_or_else(|| failed("a key"))?,
        generation,
        open,
        signature: [0; 64],
    };
    note.signature = seed(signer)?.said(&note.statement());
    Ok(remote::link::wire::Message::Note(note).encode())
}

/// docs/spec/sync/peers.yaml, Tree and Bounded: member 1 relays a note in member 3's name of its
/// link to member 2, closed at a generation past any clock, that member 3 never signed: refused
/// `identity`, so member 3's own note at a later stamp of its clock, over a fresh link, is
/// taken.
fn noted(dir: &Path) -> Result<bool, StorageError> {
    let mut session = hostile_session(dir, "noted", 3)?;
    let forged = third(&session, 1, 1 << 60, false)?;
    let own = third(&session, 3, 2, true)?;
    let at = second(&mut session)?;
    at.links.received(&at.store, 1, &forged)?;
    let refused = faults(at);
    session.link(2, 0, 1)?;
    session.pump()?;
    let at = second(&mut session)?;
    let before = at.links.counts.heard;
    at.links.received(&at.store, 2, &own)?;
    let heard = at.links.counts.heard - before;
    println!(
        "link hostile noted: a relayed note in member 3's name it never signed refused {refused:?}; member 3's own later note taken {heard} ([Forged], 1 is the law)"
    );
    Ok(heard == 1 && refused == [endpoint::peer::Fault::Forged])
}

/// docs/spec/sync/peers.yaml, Bounded: bytes that do not decode refuse their link `contract`.
fn undecoded() -> bool {
    let greeted = endpoint::peer::State::Greeted {
        side: endpoint::peer::Side::Dialed,
        peer: endpoint::Key([0; 32]),
        kept: (),
    };
    let (_, effects) = greeted.step(endpoint::peer::Event::Fault(endpoint::peer::Fault::Garbled));
    let effects: Vec<endpoint::peer::Effect> = effects.iter().collect();
    println!(
        "link hostile undecoded: bytes that do not decode give {effects:?} ([Refuse(Contract), Part] is the law)"
    );
    effects
        == [
            endpoint::peer::Effect::Refuse(endpoint::Refusal::Contract),
            endpoint::peer::Effect::Part,
        ]
}

/// An item id that counts each comparison of it with another.
struct Probed(sequence::chunk::items::ItemId);

static PROBES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl std::hash::Hash for Probed {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl PartialEq for Probed {
    fn eq(&self, other: &Self) -> bool {
        PROBES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0 == other.0
    }
}

impl Eq for Probed {}

/// `n` item ids of one writer whose counters, each within 2^53 - 1, give `FxHash`'s finished hash
/// one value in its low 20 bits, hashbrown's bucket, and in its top 7, hashbrown's tag: `FxHash`'s
/// state is `(h + counter) * K`, rotated left 26 as it finishes, so the counter that gives any
/// chosen state is one multiply by K's inverse.
fn colliding(n: usize) -> Vec<sequence::chunk::items::ItemId> {
    use std::hash::BuildHasher as _;
    const K: u64 = 0xf135_7aea_2e62_a9c5;
    let mut inverse = K;
    for _ in 0..5 {
        inverse = inverse.wrapping_mul(2_u64.wrapping_sub(K.wrapping_mul(inverse)));
    }
    let author = sequence::chunk::key::Author::new(
        sequence::chunk::key::Who::Index(1),
        sequence::chunk::key::Minter::Device,
    );
    let id = |counter: i64| sequence::chunk::items::ItemId { author, counter };
    let base = rustc_hash::FxBuildHasher.hash_one(id(0)).rotate_right(26);
    let fixed: u64 = ((1 << 27) - 1) << 31;
    let mut out = Vec::with_capacity(n);
    let mut free = 0_u64;
    while out.len() < n {
        free += 1;
        let state = (free & ((1 << 31) - 1)) | ((free >> 31) << 58) | fixed;
        let counter = state.wrapping_sub(base).wrapping_mul(inverse);
        if let Ok(counter) = i64::try_from(counter)
            && counter > 0
            && counter.cast_unsigned() <= sequence::SAFE
        {
            out.push(id(counter));
        }
    }
    out
}

/// The comparisons the engine's map of item ids makes holding and finding `ids`, each once.
fn probes(ids: &[sequence::chunk::items::ItemId]) -> u64 {
    PROBES.store(0, std::sync::atomic::Ordering::Relaxed);
    let mut map: sequence::chunk::Chosen<Probed, usize> = sequence::chunk::Chosen::default();
    for (at, id) in ids.iter().enumerate() {
        map.insert(Probed(*id), at);
    }
    let missed = ids
        .iter()
        .filter(|id| !map.contains_key(&Probed(**id)))
        .count();
    PROBES.load(std::sync::atomic::Ordering::Relaxed) + missed as u64
}

/// docs/spec/sync/peers.yaml, Bounded: item ids a writer chose to collide under `FxHash`, 1,000
/// and 10,000 of them, in the map a list's and a tree's render and diff hold their ids in: the
/// comparisons an id.
fn collided() -> bool {
    let (small, large) = (colliding(1_000), colliding(10_000));
    let (few, many) = (probes(&small), probes(&large));
    let (each_few, each_many) = (few as f64 / 1_000.0, many as f64 / 10_000.0);
    let ratio = each_many / each_few.max(1.0);
    println!(
        "link hostile collided: chosen ids compared {few} times at 1,000 ({each_few:.1} an id), {many} at 10,000 ({each_many:.1} an id, {ratio:.2}x) (within 2x an id is the law)"
    );
    ratio <= 2.0
}

/// docs/spec/sync/peers.yaml, Link, Bounded: the handshake is one state. A second `hello` on a
/// greeted link faults it `Garbled` and holds nothing again, and a frame on a link whose far end's
/// `hello` has not arrived faults it `Garbled`, placed nowhere.
fn greeted(dir: &Path) -> Result<bool, StorageError> {
    let mut session = hostile_session(dir, "greeted", 2)?;
    let hello = remote::link::wire::Message::Hello {
        vector: Vec::new(),
        tips: Vec::new(),
    }
    .encode();
    let at = second(&mut session)?;
    let mut held = 0;
    at.links.received(&at.store, 1, &hello)?;
    let mut again = Vec::new();
    for effect in at.links.effects() {
        match effect {
            Effect::Link {
                event: endpoint::peer::Event::Hello(endpoint::peer::Hello::Held),
                ..
            } => held += 1,
            Effect::Link {
                event: endpoint::peer::Event::Fault(fault),
                ..
            } => again.push(fault),
            _ => {}
        }
    }
    let key = *session.keys.first().ok_or_else(|| failed("a key"))?;
    let at = second(&mut session)?;
    at.links.opened(&at.store, 2, key)?;
    at.links.effects().for_each(drop);
    at.links
        .received(&at.store, 2, &framed(1, 1, 1, Vec::new())?)?;
    let early = faults(at);
    let placed = holds(at, 1)?;
    println!(
        "link hostile greeted: a second hello refused {again:?}, held again {held}; a frame before hello refused {early:?}, placed {placed} ([Garbled], 0; [Garbled], false is the law)"
    );
    Ok(again == [endpoint::peer::Fault::Garbled]
        && held == 0
        && early == [endpoint::peer::Fault::Garbled]
        && !placed)
}

/// docs/spec/sync/peers.yaml, Signed, Stamp, Members, Link: what a hostile member can send.
fn hostile(dir: &Path) -> Result<bool, StorageError> {
    let mut held = true;
    held &= stamped(dir)?;
    held &= forged(dir)?;
    held &= amplified(dir)?;
    held &= exiled(dir)?;
    held &= crowded(dir)?;
    held &= verdicts(dir)?;
    held &= noted(dir)?;
    held &= undecoded();
    held &= collided();
    held &= declared(dir)?;
    Ok(held)
}

/// docs/spec/sync/peers.yaml, Bounded: a message declaring 2^40 bytes, followed by 64 KiB of them,
/// faults its link `Oversize` at once, never buffered toward the length it declares.
fn declared(dir: &Path) -> Result<bool, StorageError> {
    let mut session = hostile_session(dir, "declared", 2)?;
    let at = second(&mut session)?;
    let mut head = value::Writer::new();
    head.u64(1 << 40);
    let mut bytes = head.finish();
    bytes.resize(bytes.len() + (64 << 10), 9);
    at.links.received(&at.store, 1, &bytes)?;
    let faulted = faults(at);
    let alive = alive(&mut session, 2, 1)?;
    println!(
        "link hostile declared: 2^40 bytes declared, 64 KiB sent: refused {faulted:?}, replication after {alive} ([Oversize], true is the law)"
    );
    Ok(faulted == [endpoint::peer::Fault::Oversize] && alive)
}

const MB: usize = 1 << 20;

fn stream(dir: &Path) -> Result<bool, StorageError> {
    let mut held = true;
    for length in [MB, 10 * MB] {
        let read = 64 * 1024;
        let moved = arrive(dir, length, read)?;
        let relayed = owe(length, read);
        let link = moved as f64 / length as f64;
        let relay = relayed as f64 / length as f64;
        println!(
            "link stream {} MB in 64 KB reads: link buffer moved {moved} B ({link:.3} a message byte); relay buffer moved {relayed} B ({relay:.3} a byte)",
            length / MB
        );
        held &= link <= 2.0 && relay <= 2.0;
    }
    Ok(held)
}

/// The formation at 2, 8, 32 and 64 members, its gate the walks a note heard at 64 against 8.
fn forms(dir: &Path) -> Result<bool, StorageError> {
    let mut small = 1.0_f64;
    let mut held = true;
    for m in [2, 8, 32, 64] {
        let formed = form(dir, m)?;
        print(&formed);
        if m == 8 {
            small = formed.a_note.max(1.0);
        }
        if m == 64 {
            let ratio = formed.a_note / small;
            println!("link form: walks a note heard at 64 / 8 members {ratio:.2}x (bound 16x)");
            held &= ratio <= 16.0;
        }
    }
    Ok(held)
}

fn print(formed: &Formed) {
    println!(
        "link form {} members: a member heard {:.0} notes and dropped {:.0} copies it held unverified, the tree's walks visited {:.0} ({:.1} a note heard), {:.0} messages, {:.0} B sent",
        formed.m,
        formed.heard,
        formed.copies,
        formed.visits,
        formed.a_note,
        formed.messages,
        formed.bytes
    );
}

const ROWS: [&str; 14] = [
    "form", "stream", "waiting", "lost", "fresh", "placed", "behind", "slots", "spent", "hostile",
    "declared", "greeted", "socket", "idle",
];

fn row(name: &str, dir: &Path) -> Option<Result<bool, StorageError>> {
    Some(match name {
        "form" => forms(dir),
        "stream" => stream(dir),
        "waiting" => waiting(dir),
        "lost" => lost(dir),
        "fresh" => fresh(dir),
        "placed" => placed(dir),
        "behind" => behind(dir),
        "slots" => slots(),
        "spent" => spent(),
        "hostile" => hostile(dir),
        "declared" => declared(dir),
        "greeted" => greeted(dir),
        "socket" => Ok(socket()),
        "idle" => Ok(idle()),
        _ => return None,
    })
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let dir = |at: usize| {
        args.get(at).map_or_else(
            || std::env::temp_dir().join("device-harness").join("link"),
            std::path::PathBuf::from,
        )
    };
    let name = args.first().map(String::as_str);
    let rows: Vec<(&str, Result<bool, StorageError>)> = match name {
        Some("all") => ROWS
            .into_iter()
            .filter_map(|name| row(name, &dir(1)).map(|outcome| (name, outcome)))
            .collect(),
        Some(name) => ROWS
            .into_iter()
            .find(|row| *row == name)
            .and_then(|found| row(found, &dir(1)).map(|outcome| (found, outcome)))
            .into_iter()
            .collect(),
        None => Vec::new(),
    };
    if rows.is_empty() {
        eprintln!(
            "usage: bench-peer link form [dir] | stream [dir] | waiting [dir] | lost [dir] | fresh [dir] | placed [dir] | behind [dir] | slots | spent | hostile [dir] | declared [dir] | greeted [dir] | socket | idle | all [dir]"
        );
        return ExitCode::FAILURE;
    }
    let mut green = true;
    for (name, outcome) in rows {
        match outcome {
            Ok(true) => println!("link {name}: held"),
            Ok(false) => {
                println!("link {name}: RED a gate is not held");
                green = false;
            }
            Err(error) => {
                println!("link {name}: RED {error}");
                green = false;
            }
        }
    }
    if green {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
