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
//! - `stream [dir]`: a message of 1 MB and of 10 MB arriving in 64 KB reads, and the endpoint's
//!   relay owing them written 64 KB at a time: the bytes each buffer moved a message byte, held
//!   within 2 at both sizes.
#![expect(
    clippy::cast_precision_loss,
    reason = "a harness: its shares and ratios are reported, never exact"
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

fn member(
    dir: &Path,
    label: &str,
    me: u32,
    signers: &[(u32, Key)],
) -> Result<Member, StorageError> {
    let path = dir.join(label);
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(dir).map_err(|error| failed(&error.to_string()))?;
    let path = path.to_string_lossy().into_owned();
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
    let signature = seed(author)?.framed(&bytes.finish());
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
    let path = dir.join("fresh");
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(dir).map_err(|error| failed(&error.to_string()))?;
    let path = path.to_string_lossy().into_owned();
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
                .retire(None, through)?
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
        owners.retire(Some(at), i64::from(at))?;
    }
    owners.spend(&|_, _| false);
    let mut bytes = value::Writer::new();
    owners.encode(&mut bytes);
    Ok((owners.spent.len(), bytes.finish().len()))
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
        "link form {} members: a member heard {:.0} notes, the tree's walks visited {:.0} ({:.1} a note heard), {:.0} messages, {:.0} B sent",
        formed.m, formed.heard, formed.visits, formed.a_note, formed.messages, formed.bytes
    );
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let dir = |at: usize| {
        args.get(at).map_or_else(
            || std::env::temp_dir().join("device-harness").join("link"),
            std::path::PathBuf::from,
        )
    };
    let outcome = match args.first().map(String::as_str) {
        Some("form") => {
            if let Some(Ok(m)) = args.get(1).map(|m| m.parse::<usize>()) {
                form(&dir(2), m).map(|formed| {
                    print(&formed);
                    true
                })
            } else {
                forms(&dir(1))
            }
        }
        Some("stream") => stream(&dir(1)),
        Some("waiting") => waiting(&dir(1)),
        Some("lost") => lost(&dir(1)),
        Some("fresh") => fresh(&dir(1)),
        Some("slots") => slots(),
        Some("spent") => spent(),
        _ => {
            eprintln!(
                "usage: bench-peer link form [m] [dir] | stream [dir] | waiting [dir] | lost [dir] | fresh [dir] | slots | spent"
            );
            return ExitCode::FAILURE;
        }
    };
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("link: a gate is not held");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("link: {error}");
            ExitCode::FAILURE
        }
    }
}
