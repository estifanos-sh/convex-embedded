//! `outboxed <notes pack> <socket> [dir]`: what a long offline session's outbox costs in the notes
//! demo, real kernel cores over the demo's pack and its deployment's functions in process, as
//! `spaced.rs` plays them. Alice's device goes offline in a space of each kind and makes `n` and
//! `10n` writes, each a New page (`pages:create`) then a title edit of that page
//! (`pages:editTitle`), as the demo's editor writes them, and reconnects.
//!
//! Reported, each a write: the bytes the outbox's current file holds beside the bytes of the
//! write's own arguments, split into its frames' sealing, its records' heads, each record kind's
//! bodies and a coded call's parts (docs/spec/storage/outbox.md, Frame, Records, Coded); and the
//! wall time from the reconnect until the deployment answered every write, beside the deployment
//! running the same writes as plain Convex mutations. Gated: the device's work a write from the
//! reconnect until its queue is empty, its allocations, bytes allocated and store operations,
//! grows at most twofold from `n` to `10n` (AGENTS.md, Principle 7; docs/spec/storage/outbox.md,
//! Replay); the bytes the session left dead stay within its live ones or a reserve, and a reserve
//! (docs/spec/storage/outbox.md, Synced); the drain's idle wakes fold the live log at most once,
//! however many calls it settles (docs/spec/storage/maintenance.md, Called); and a device online
//! whose host syncs in the core's turn answers idle owing no maintenance a wake would pay
//! (docs/spec/storage/maintenance.md, Unit).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use binding::{CallKind, CoreInput};
use value::Value;

use super::spaced::{id, space};
use super::{Driven, Peer, Socket, World, object, token};
use crate::HEAP;
use bench_trace::phases;

/// The writes a session queues: `n` and `10n`, a write one call.
const SIZES: [usize; 2] = [1_000, 10_000];
const KINDS: [&str; 2] = ["private", "shared"];
/// The most a write's work may grow from `n` to `10n` writes.
const GROWTH: f64 = 2.0;
/// The settle rounds the reconnect may take, the drain of `10n` writes among them.
const ROUNDS: usize = 1_000_000;
/// The online title edits [`rest`] makes, enough that the dead bytes they leave make the outbox's
/// compaction due several times past its reserve.
const RESTED: usize = 1_000;

/// docs/spec/storage/maintenance.md, Called, Unit: a device online in a space of `kind` whose host
/// syncs each fence in the core's turn, as the addon's does, edits one page's title `RESTED`
/// times: how many of its idle answers owed maintenance a wake would pay.
fn rest(pack: &str, program: &str, dir: &Path, kind: &str) -> Result<u64, String> {
    let mut world = world(program)?;
    let mut alice = Peer::new(
        "alice",
        1,
        Driven::apart(pack, &dir.join(format!("{kind}-rested")))?,
    );
    alice.token = token("alice");
    alice.boot()?;
    alice.driven.inline();
    world.peers.push(alice);
    world.settle()?;
    if let Some(peer) = world.peers.first_mut() {
        peer.driven.unpaid = Some(0);
    }
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String(kind.to_owned())),
            ("name", Value::String("Mine".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    let page = world.call(0, CallKind::Mutation, "pages:create", &create(&space, 0))?;
    for at in 0..RESTED {
        world.call(
            0,
            CallKind::Mutation,
            "pages:editTitle",
            &edit(&space, &page, at),
        )?;
    }
    let unpaid = world.peers.first().and_then(|peer| peer.driven.unpaid);
    world.socket.close();
    unpaid.ok_or_else(|| "no device".to_owned())
}

/// Gates [`rest`]: none of its idle answers owed maintenance a wake would pay.
fn rested(pack: &str, program: &str, dir: &Path, kind: &str) -> Result<(), String> {
    let unpaid = rest(pack, program, dir, kind)?;
    println!(
        "gate {}",
        serde_json::json!({
            "gate": format!("outboxed {kind}: idle answers owing maintenance a wake would pay, a host syncing in the turn"),
            "n": RESTED, "at": unpaid, "bound": "= 0", "pass": unpaid == 0,
        })
    );
    if unpaid > 0 {
        return Err(format!(
            "{kind}: {unpaid} idle answers owed maintenance a wake would pay"
        ));
    }
    Ok(())
}

/// One session's measures.
struct Session {
    writes: usize,
    args: u64,
    anatomy: storage::outbox::Anatomy,
    /// The work from the reconnect until the device's queue is empty: its allocations, bytes
    /// allocated and store operations, and the documents the deployment's index ranges looked at.
    work: [u64; 4],
    /// The folds of the live log an idle wake called from the reconnect until its queue is empty.
    idled: u64,
    /// The field reads a held turn made again in the drain (docs/spec/sync/remote.yaml, Transited).
    replaced: u64,
    /// The row ids a push's dispatch or a held turn resolved again after it had resolved them
    /// (docs/spec/storage/ids.md, Behind).
    repeated: u64,
    /// The store reads of the field replica record in the drain (docs/spec/sync/reclaim.yaml, Wait).
    replica: u64,
    /// The drain's dispatches entered and run to the queue, the runs a keys wait made again with no
    /// event that could key it, and the sends no such event preceded (docs/spec/fields/log.yaml,
    /// Unlanded).
    keyless: [u64; 5],
    /// The queue walks of the drain and the most Origin reads one made (docs/spec/storage/layout.md,
    /// `OriginLog`).
    walked: (u64, u64, u64),
    /// The stacks the deployment captured for its reads in the drain, which no check here names.
    sited: u64,
    /// The validators the deployment's functions built in the drain.
    built: u64,
    pushes: usize,
    /// The device's work in the drain by phase of the store: entries, allocations, bytes.
    phases: Vec<(&'static str, [u64; 3])>,
    drained: u128,
    /// Plain Convex running the same writes, in a shared space alone: a private space's titles are
    /// sealed, which plain Convex has no form of.
    plain: Option<u128>,
}

fn args_bytes(args: &Value) -> u64 {
    let mut measured = value::Writer::measure();
    args.write(&mut measured);
    measured.size() as u64
}

fn world(program: &str) -> Result<World, String> {
    Ok(World {
        socket: Socket::serving(program, "notes", 0)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: std::collections::BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    })
}

fn create(space: &Value, at: usize) -> Value {
    object(&[
        ("space", space.clone()),
        ("parent", Value::Null),
        ("after", Value::Null),
        ("title", Value::String(format!("Note {at}"))),
    ])
}

fn edit(space: &Value, page: &Value, at: usize) -> Value {
    object(&[
        ("space", space.clone()),
        ("id", page.clone()),
        ("title", Value::String(format!("Note {at} edited"))),
    ])
}

#[expect(
    clippy::too_many_lines,
    reason = "one session: its writes offline, its reconnect's drain and plain Convex's run of them"
)]
fn session(
    pack: &str,
    program: &str,
    dir: &Path,
    kind: &str,
    writes: usize,
) -> Result<Session, String> {
    let mut world = world(program)?;
    let mut alice = Peer::new(
        "alice",
        1,
        Driven::apart(pack, &dir.join(format!("{kind}-{writes}")))?,
    );
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String(kind.to_owned())),
            ("name", Value::String("Mine".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    world.network(0, false)?;
    let mut args = 0;
    let mut page = Value::Null;
    for at in 0..writes {
        let (name, called) = if at % 2 == 0 {
            ("pages:create", create(&space, at))
        } else {
            ("pages:editTitle", edit(&space, &page, at))
        };
        args += args_bytes(&called);
        let returned = world.call(0, CallKind::Mutation, name, &called)?;
        if at % 2 == 0 {
            page = returned;
        }
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    let anatomy = peer
        .driven
        .core
        .outbox_anatomy()
        .map_err(|error| error.to_string())?;
    let operations = peer.driven.core.store_operations();
    let idled = peer.driven.core.store_idled();
    remote::PLACED.with_borrow_mut(|placed| placed.1 = 0);
    remote::REPEATED.with_borrow_mut(|repeated| repeated.again = 0);
    storage::REPLICA.store(0, std::sync::atomic::Ordering::Relaxed);
    let _unwalked = storage::Walked::take();
    let keyless = remote::KEYLESS.with_borrow(|keyless| {
        [
            keyless.entered,
            keyless.ran,
            keyless.retried,
            keyless.unheard,
            keyless.read,
        ]
    });
    peer.driven.heard = Some(Vec::new());
    let before = world.socket.pushes()?.len();
    let (examined, sited, built) = (
        world.socket.counted("examined")?,
        world.socket.counted("sited")?,
        world.socket.counted("built")?,
    );
    phases::clear();
    let started = Instant::now();
    let (usage, drained) = HEAP.measure(|| {
        let peer = world.peers.first_mut().ok_or("no device")?;
        peer.online = true;
        peer.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        world.settle_within(ROUNDS).map(drop)
    });
    let drained_in = started.elapsed().as_micros();
    let phases = phases::take();
    drained?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let operations = peer.driven.core.store_operations() - operations;
    let idled = peer.driven.core.store_idled() - idled;
    let replaced = remote::PLACED.with_borrow(|placed| placed.1);
    let repeated = remote::REPEATED.with_borrow(|repeated| repeated.again);
    let replica = storage::REPLICA.load(std::sync::atomic::Ordering::Relaxed);
    let walked = storage::Walked::take();
    let keyless = remote::KEYLESS.with_borrow(|after| {
        [
            after.entered - keyless[0],
            after.ran - keyless[1],
            after.retried - keyless[2],
            after.unheard - keyless[3],
            after.read - keyless[4],
        ]
    });
    let examined = world.socket.counted("examined")? - examined;
    let sited = world.socket.counted("sited")? - sited;
    let built = world.socket.counted("built")? - built;
    let pushed = world.socket.pushes()?.split_off(before);
    let answered: u64 = pushed
        .iter()
        .filter_map(|push| push["answered"].as_u64())
        .sum();
    let pages = world.socket.rows("pages")?.len();
    if answered != writes as u64 || pages != writes.div_ceil(2) {
        return Err(format!(
            "{kind} {writes}: the reconnect answered {answered} writes and the deployment holds {pages} pages"
        ));
    }
    let follow = world.socket.pulls("follow")?;
    if follow["failed"].as_u64().unwrap_or(0) > 0 {
        return Err(format!(
            "{kind} {writes}: {} of {} follow reads failed, the first {}",
            follow["failed"], follow["runs"], follow["error"]
        ));
    }
    let plain = if kind == "shared" {
        let session = world.peers.first().ok_or("no device")?.session;
        world.socket.seat(session);
        let space = serde_json::Value::String(space.as_str().unwrap_or_default().to_owned());
        let started = Instant::now();
        let mut page = serde_json::Value::Null;
        for at in 0..writes {
            if at % 2 == 0 {
                page = world.socket.write(
                    "pages:create",
                    &serde_json::json!({ "space": space, "parent": null, "after": null, "title": format!("Note {at}") }),
                )?;
            } else {
                world.socket.write(
                    "pages:editTitle",
                    &serde_json::json!({ "space": space, "id": page, "title": format!("Note {at} edited") }),
                )?;
            }
        }
        Some(started.elapsed().as_micros())
    } else {
        None
    };
    world.socket.close();
    Ok(Session {
        writes,
        args,
        anatomy,
        work: [usage.blocks, usage.allocated, operations, examined],
        idled,
        replaced,
        repeated,
        replica,
        keyless,
        walked,
        sited,
        built,
        pushes: pushed.len(),
        phases,
        drained: drained_in,
        plain,
    })
}

/// The rooms [`stood`] opens and the writes it queues before them: `n` and `10n` of each.
const STOOD: [usize; 2] = [10, 100];

/// docs/spec/sync/peers.yaml, Superseded: Alice and Bob share `rooms` spaces; offline, Alice
/// writes `rooms` pages in a private space of hers, whose pushes frame no room, then creates
/// `rooms` shared spaces, each opening its room over the queue: the Origin records the restores of
/// those rooms read.
fn stood(pack: &str, program: &str, dir: &Path, rooms: usize) -> Result<u64, String> {
    let (mut world, _, _) = space(pack, program, &dir.join(format!("stood-{rooms}")), 0)?;
    for at in 1..rooms {
        let shared = world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[
                ("kind", Value::String("shared".to_owned())),
                ("name", Value::String(format!("Space {at}"))),
            ]),
        )?;
        world.call(
            0,
            CallKind::Mutation,
            "members:create",
            &object(&[
                ("space", shared),
                ("user", Value::String("bob".to_owned())),
                ("name", Value::String("bob".to_owned())),
                ("role", Value::String("editor".to_owned())),
            ]),
        )?;
    }
    let private = world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("private".to_owned())),
            ("name", Value::String("Mine".to_owned())),
        ]),
    )?;
    world.settle()?;
    world.network(0, false)?;
    for at in 0..rooms {
        world.call(0, CallKind::Mutation, "pages:create", &create(&private, at))?;
    }
    storage::FRAMED.store(0, std::sync::atomic::Ordering::Relaxed);
    for at in 0..rooms {
        world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[
                ("kind", Value::String("shared".to_owned())),
                ("name", Value::String(format!("Offline {at}"))),
            ]),
        )?;
    }
    let framed = storage::FRAMED.load(std::sync::atomic::Ordering::Relaxed);
    world.socket.close();
    Ok(framed)
}

/// Gates the Origin records the restores of rooms opened over a queue read, a room and a queued
/// write, flat from `n` to `10n` (docs/spec/sync/peers.yaml, Superseded; AGENTS.md, Principle 7).
fn stand(pack: &str, program: &str, dir: &Path, red: &mut Vec<String>) {
    let [small, large] = STOOD;
    let measured = stood(pack, program, dir, small)
        .and_then(|at| stood(pack, program, dir, large).map(|at_m| (at, at_m)));
    let (at, at_m) = match measured {
        Ok(measured) => measured,
        Err(failure) => {
            eprintln!("RED stood: {failure}");
            red.push(failure);
            return;
        }
    };
    let growth = per(at_m, large) / per(at, small).max(1.0);
    let pass = growth <= GROWTH;
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "outboxed: Origin records the restores of rooms opened over a queue read, a room and a queued write",
            "n": small, "m": large, "at": at, "atM": at_m, "growth": growth,
            "bound": "<= 2x", "pass": pass,
        })
    );
    if !pass {
        red.push(format!(
            "stood: {large} rooms over {large} queued writes read {at_m} Origin records"
        ));
    }
}

#[expect(clippy::cast_precision_loss, reason = "counts of a bench run")]
fn per(total: u64, writes: usize) -> f64 {
    total as f64 / writes as f64
}

fn report(kind: &str, session: &Session) {
    let Session {
        writes,
        args,
        anatomy,
        work,
        idled,
        replaced: _,
        repeated: _,
        replica: _,
        keyless,
        walked,
        pushes,
        phases,
        drained,
        plain,
        sited,
        built,
    } = session;
    let writes = *writes;
    println!(
        "outboxed {kind} {writes}: file {:.1} B a write, args {:.1}, overhead {:.1}; sealing {:.1}, heads {:.1}, frames {}",
        per(anatomy.file, writes),
        per(*args, writes),
        per(anatomy.file.saturating_sub(*args), writes),
        per(anatomy.sealing, writes),
        per(anatomy.heads, writes),
        anatomy.frames,
    );
    for (record, bytes) in &anatomy.kinds {
        println!(
            "  record 0x{record:02x}: {:.1} B a write",
            per(*bytes, writes)
        );
    }
    println!(
        "  batches live {:.1}, live {:.1}, dead {:.1} B a write",
        per(anatomy.batched, writes),
        per(anatomy.live, writes),
        per(anatomy.dead, writes)
    );
    for (part, bytes) in &anatomy.parts {
        println!("  coded {part}: {:.1} B a write", per(*bytes, writes));
    }
    let mut phases = phases.clone();
    phases.sort_by_key(|(_, counts)| std::cmp::Reverse(counts[2]));
    for (phase, [entries, blocks, bytes]) in phases.iter().take(12) {
        println!(
            "  phase {phase}: {:.2} entries, {:.1} allocations, {:.0} bytes a write",
            per(*entries, writes),
            per(*blocks, writes),
            per(*bytes, writes),
        );
    }
    println!(
        "  dispatch: {:.2} entered, {:.2} run a write; {} keys runs again, {} sends unheard",
        per(keyless[0], writes),
        per(keyless[1], writes),
        keyless[2],
        keyless[3],
    );
    println!(
        "  walks: {} queue walks, the most Origin reads one made {} beside {} of the rooms it framed",
        walked.0, walked.1, walked.2
    );
    println!(
        "  reconnect: {:.1} allocations, {:.0} bytes, {:.2} store operations, {:.1} deployment documents examined a write; {built} validators built; {sited} read stacks captured; {idled} idle folds; {pushes} pushes; drained in {} ms, plain Convex {}",
        per(work[0], writes),
        per(work[1], writes),
        per(work[2], writes),
        per(work[3], writes),
        drained / 1000,
        plain.map_or_else(
            || "not comparable (sealed titles)".to_owned(),
            |plain| format!("{} ms", plain / 1000)
        ),
    );
}

/// The gates over a session of `kind` at `n` writes, `small`, and at `10n`, `large`, each failure
/// pushed onto `red`.
/// Gates the Origin reads one queue walk makes (docs/spec/storage/layout.md, `OriginLog`).
fn walked(kind: &str, small: &Session, large: &Session, red: &mut Vec<String>) {
    let pass = small.walked.1 <= 2 && large.walked.1 <= 2;
    println!(
        "gate {}",
        serde_json::json!({
            "gate": format!("outboxed {kind}: Origin reads a queue walk makes beside one a room its push framed, a push's records and the runtimes"),
            "n": small.writes, "m": large.writes, "at": small.walked.1, "atM": large.walked.1,
            "bound": "<= 2", "pass": pass,
        })
    );
    if !pass {
        red.push(format!(
            "{kind}: a queue walk read {} Origin records at {} writes",
            large.walked.1, large.writes
        ));
    }
}

fn paired(kind: &str, small: &Session, large: &Session, red: &mut Vec<String>) {
    for (at, counter) in [
        "allocations",
        "bytes allocated",
        "store operations",
        "deployment documents its index ranges examined",
    ]
    .iter()
    .enumerate()
    {
        let growth = per(large.work[at], large.writes)
            / per(small.work[at], small.writes).max(f64::MIN_POSITIVE);
        let pass = growth <= GROWTH;
        println!(
            "gate {}",
            serde_json::json!({
                "gate": format!("outboxed {kind}: reconnect {counter} a write"),
                "n": small.writes, "m": large.writes, "growth": (growth * 100.0).round() / 100.0,
                "bound": "<= 2x", "pass": pass,
            })
        );
        if !pass {
            red.push(format!(
                "{kind}: reconnect {counter} a write grew {growth:.2}x"
            ));
        }
    }
    walked(kind, small, large, red);
    let counts = [
        (
            "read stacks the deployment captured in a drain no check names",
            [small.sited, large.sited],
            "= 0",
            small.sited == 0 && large.sited == 0,
        ),
        (
            "validators the deployment built a drain, each crossing's once",
            [small.built, large.built],
            "atM <= at",
            large.built <= small.built,
        ),
        (
            "folds of the live log an idle wake calls a drain",
            [small.idled, large.idled],
            "<= 1",
            small.idled <= 1 && large.idled <= 1,
        ),
        (
            "dispatches a keys wait runs again with no event that could key it",
            [small.keyless[2], large.keyless[2]],
            "= 0",
            small.keyless[2] == 0 && large.keyless[2] == 0,
        ),
        (
            "dispatches that read the queue while a keys wait holds",
            [small.keyless[4], large.keyless[4]],
            "= 0",
            small.keyless[4] == 0 && large.keyless[4] == 0,
        ),
        (
            "field places and grants a held turn reads again in a drain",
            [small.replaced, large.replaced],
            "= 0",
            small.replaced == 0 && large.replaced == 0,
        ),
        (
            "row ids a push's dispatch or a held turn resolves again",
            [small.repeated, large.repeated],
            "= 0",
            small.repeated == 0 && large.repeated == 0,
        ),
        (
            "field replica records the drain reads from the store",
            [small.replica, large.replica],
            "<= 2x",
            large.replica <= 2 * small.replica.max(1),
        ),
    ];
    for (gate, [at, at_m], bound, pass) in counts {
        println!(
            "gate {}",
            serde_json::json!({
                "gate": format!("outboxed {kind}: {gate}"),
                "n": small.writes, "m": large.writes, "at": at, "atM": at_m,
                "bound": bound, "pass": pass,
            })
        );
        if !pass {
            red.push(format!(
                "{kind}: {gate}: {at_m} at {} writes, {at} at {}",
                large.writes, small.writes
            ));
        }
    }
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale outboxed <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("bench-outboxed"),
        std::path::PathBuf::from,
    );
    bench_trace::phased();
    let mut red = Vec::new();
    stand(pack, program, &dir, &mut red);
    for kind in KINDS {
        if let Err(failure) = rested(pack, program, &dir, kind) {
            eprintln!("RED {failure}");
            red.push(failure);
        }
        let mut ran = Vec::new();
        for writes in SIZES {
            match session(pack, program, &dir, kind, writes) {
                Ok(session) => {
                    report(kind, &session);
                    let reserve = storage::outbox::RESERVE as u64;
                    let bounded =
                        session.anatomy.dead <= session.anatomy.live.max(reserve) + reserve;
                    println!(
                        "gate {}",
                        serde_json::json!({
                            "gate": format!("outboxed {kind}: offline dead bytes within the live ones or a reserve, and a reserve"),
                            "n": writes, "dead": session.anatomy.dead, "live": session.anatomy.live,
                            "bound": "<= max(live, reserve) + reserve", "pass": bounded,
                        })
                    );
                    if !bounded {
                        red.push(format!(
                            "{kind} {writes}: offline dead bytes {} past live {} and a reserve",
                            session.anatomy.dead, session.anatomy.live
                        ));
                    }
                    ran.push(session);
                }
                Err(failure) => {
                    eprintln!("RED {failure}");
                    red.push(failure);
                }
            }
        }
        if let [small, large] = ran.as_slice() {
            paired(kind, small, large, &mut red);
        }
    }
    if red.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
