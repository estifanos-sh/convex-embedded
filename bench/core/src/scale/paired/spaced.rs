//! `spaced <notes pack> <socket> [dir]`: what one keystroke costs the deployment in the notes
//! demo's own workload, where every page table names its space's audience (rooms, held text, sealed
//! rows): real kernel cores over the demo's pack, its deployment's own functions in process
//! (`socket.mjs notes`, `packages/embedded/bench/oracle/socket.ts`, `APPLICATIONS`), and links
//! played in process as `paired.rs` plays them. Alice signs in, creates a shared space
//! (`spaces:create`) with a page (`pages:create`) and invites to it by link
//! (`_embedded/keys:invite`); Bob unlocks the link, and Alice adds him (`members:create`), which
//! the link pins. The demo's own link row (`invites:create`, `spaces:join`) is not taken: the
//! oracle's store holds the application's tables and the component's under one name each, and the
//! component's `invites` row of the token reads as the link already taken. Each watches the page as
//! the demo's page view does and inserts a block of their own (`blocks:insert`). Both go offline,
//! each types `depth` keystrokes into their own block as the demo's editor sends them
//! (`blocks:type`, its whole input with the text it showed), and both return together, their pushes
//! interleaved on one deployment. At depths 1, 19 and 1,000, each in a fresh world.
//!
//! Per push and per settle (the `_settle` jobs a push schedules): the component calls by name, the
//! documents read and written by table, the conflicts Convex's OCC check would find, by pair and
//! `table.index[fields]` read, and the push answer's `trace` segments (docs/spec/sync/status.yaml,
//! Hosted), wall time in process, reported and never gated. Gated, each by the rule it holds:
//! documents within 1.6 times a plain Convex patch of the rows a keystroke touches plus the
//! documents the spec names (principles.Cost); no write conflict of any kind
//! (fields/log.yaml, Root, Spelled; owner rulings 11-03 and 11-14); exactly one application call of
//! the component a push and a settle, a component function's own nested calls reported beside it
//! (mutations/replay.yaml, Admitted; owner ruling 11-09); and every keystroke landed.
//!
//! F1, in a fresh world at text lengths 200 and 2,000: Alice types into her block online, one
//! keystroke landed before the next, while Bob, who typed into it once, follows it; the bytes the
//! deployment hands Bob a keystroke by the request's kind, gated on the held field's landings
//! (`chunks`, `status`, `markers`, `follow`) flat at 10x the text (principles.Cost).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::{Driven, Peer, Socket, URL, World, object, request, token};

const DEPTHS: [u64; 3] = [1, 19, 1_000];
/// The rounds of every device's turn the return may take before the world is called stalled.
const ROUNDS: usize = 100_000;
/// The application's settle module, whose jobs a push schedules.
const SETTLE: &str = "_embedded/transport/_settle:";
const SPACE: u32 = 11;
const PAGE: u32 = 12;
const BLOCKS: u32 = 13;
const OUTLINE: u32 = 14;
const MEMBERS: u32 = 15;
const LISTED: u32 = 16;
const NAMED: u32 = 17;
const SPACES: u32 = 18;
/// What `blocks:type` (`demos/notes/convex/blocks.ts`) reads and writes run as a plain Convex
/// mutation, as Convex counts it: the block (`open`), the caller's `members` row and the page's
/// `meta` row (`live`), and the block again under its patch, which writes it.
const PLAIN: (f64, f64) = (4.0, 1.0);
/// The documents the spec adds to a keystroke beyond the plain run: each collaborative field it
/// writes (`content`, `text`, `seen`) appends one field log row over the base it reads
/// (fields/log.yaml, Spelled), and the record's receipt (mutations/admission.yaml, Resend).
const SPEC_READ: [&str; 3] = ["content base", "text base", "seen base"];
const SPEC_WRITTEN: [&str; 4] = ["content row", "text row", "seen row", "receipt"];

/// F1: the text lengths a member types into while another follows, one tenfold the other.
const LENGTHS: [usize; 2] = [200, 2_000];
/// The keystrokes typed at each length, one a turn, each landed before the next.
const FOLLOWED: usize = 10;
/// The seat the follower's session holds on the deployment (`Peer::new`).
const BOB: u32 = 2;
/// The reads a held field's landings travel by; a page's `rows` carry the row as Convex renders it.
const LANDINGS: [&str; 4] = ["chunks", "status", "markers", "follow"];
const FOLLOWS: &str = "F1: the bytes a follower is handed a remote keystroke into a held text, at 10x the text within 1.6x of 1x (principles.Cost)";

const DOCUMENTS: &str = "a keystroke push reads and writes within 1.6x a plain Convex patch of the rows it touches plus the documents the spec names (principles.Cost)";
const CONFLICTS: &str = "two members' pushes and their settles meet no write conflict at depths 1, 19 and 1000 (fields/log.yaml, Root, Spelled; owner rulings 11-03, 11-14)";
const CALLS: &str = "a push and a settle each make exactly one component call (mutations/replay.yaml, Admitted; owner ruling 11-09)";
const CUT: &str = "F3: a member whose socket the deployment refuses while its network stays up shows a co-member's new page in its watched page list, from its store (sync/status.yaml, States; queries/watches.yaml, Connected)";
const SEALED: &str = "a private space's name seals once its creator's device holds its membership and name row, and a plain block or title written into it is refused SEALED, whatever the device believed of the space (fields/sealed.yaml, Unkeyed, Blind)";
const LANDED: &str = "every keystroke of both members lands at depths 1, 19 and 1000";

/// One depth's pushes and settles, summed.
#[derive(Default)]
struct Spaced {
    depth: u64,
    pushes: u64,
    settles: u64,
    sent: u64,
    read: u64,
    written: u64,
    /// The documents the settles read and wrote.
    settled: (u64, u64),
    tables: BTreeMap<String, (u64, u64)>,
    settle_tables: BTreeMap<String, (u64, u64)>,
    /// Component calls by name, a push's and a settle's, its own nested calls included.
    components: BTreeMap<String, u64>,
    settle_components: BTreeMap<String, u64>,
    /// The application's calls of the component by name, a push's and a settle's, and the most
    /// and fewest one made: the crossings the owner's one call an operation counts (11-09).
    crossed: BTreeMap<String, u64>,
    settle_crossed: BTreeMap<String, u64>,
    most: (u64, u64),
    fewest: (u64, u64),
    /// The documents each function called read, those it called included, a push's and a
    /// settle's.
    reads: BTreeMap<String, u64>,
    settle_reads: BTreeMap<String, u64>,
    /// Every scheduled job run, by name.
    jobs: BTreeMap<String, u64>,
    /// Each conflict, `pair table.index[fields]`, and the pushes it met.
    conflicts: BTreeMap<String, u64>,
    conflicted: u64,
    segments: BTreeMap<String, f64>,
    failures: Vec<String>,
}

fn count(value: &serde_json::Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn tables(into: &mut BTreeMap<String, (u64, u64)>, tabled: &serde_json::Value) {
    for (kind, read) in [("read", true), ("written", false)] {
        for (table, n) in tabled[kind].as_object().into_iter().flatten() {
            let entry = into.entry(table.clone()).or_default();
            if read {
                entry.0 += count(n);
            } else {
                entry.1 += count(n);
            }
        }
    }
}

fn components(into: &mut BTreeMap<String, u64>, called: &serde_json::Value) -> u64 {
    let mut total = 0;
    for (name, n) in called.as_object().into_iter().flatten() {
        *into.entry(name.clone()).or_default() += count(n);
        total += count(n);
    }
    total
}

fn id(socket: &mut Socket, table: &str, at: usize) -> Result<Value, String> {
    socket
        .rows(table)?
        .get(at)
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or_else(|| format!("the deployment holds no {table} row {at}"))
}

/// The demo's page view on device `at`: the space, the page, its blocks and its outline.
fn watch(world: &mut World, at: usize, space: &Value, page: &Value) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
    let watches = [
        (SPACE, "spaces:get", object(&[("id", space.clone())])),
        (PAGE, "pages:get", object(&[("id", page.clone())])),
        (
            BLOCKS,
            "pages:blocks",
            object(&[("id", page.clone()), ("paginationOpts", opts)]),
        ),
        (OUTLINE, "pages:outline", object(&[("id", page.clone())])),
    ];
    peer.driven.drive(
        watches
            .into_iter()
            .map(|(watch, name, args)| CoreInput::Watch {
                watch,
                provider,
                request: request(CallKind::Query, name, &args),
                hosted: true,
            })
            .collect(),
    )?;
    world.settle()
}

/// Alice's shared space with Bob joined by link, each holding its page and a block of their own:
/// the world and each member's block.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the space, its invite, its member and their blocks"
)]
fn space(pack: &str, program: &str, dir: &Path) -> Result<(World, [Value; 2]), String> {
    let mut world = World {
        socket: Socket::serving(program, "notes")?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("shared".to_owned())),
            ("name", Value::String("Room".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    world.call(
        0,
        CallKind::Mutation,
        "pages:create",
        &object(&[
            ("space", space.clone()),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", Value::String(String::new())),
        ]),
    )?;
    let page = id(&mut world.socket, "pages", 0)?;
    let invited = world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", space.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    if invited.get("token").and_then(Value::as_str).is_none() {
        return Err("the invite answered no token".to_owned());
    }
    let text = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("no invite link")?;
    world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(text))]),
    )?;
    let alice = world.peers.first_mut().ok_or("no such device")?;
    let provider = alice.provider;
    alice.driven.drive(vec![CoreInput::Watch {
        watch: MEMBERS,
        provider,
        request: request(
            CallKind::Query,
            "members:list",
            &object(&[
                ("space", space.clone()),
                (
                    "paginationOpts",
                    object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]),
                ),
            ]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "members:create",
        &object(&[
            ("space", space.clone()),
            ("user", Value::String("bob".to_owned())),
            ("name", Value::String("bob".to_owned())),
            ("role", Value::String("editor".to_owned())),
        ]),
    )?;
    for at in 0..2 {
        watch(&mut world, at, &space, &page)?;
    }
    for at in 0..2 {
        world.call(
            at,
            CallKind::Mutation,
            "blocks:insert",
            &object(&[
                ("space", space.clone()),
                ("page", page.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("type", Value::String("paragraph".to_owned())),
                ("props", object(&[])),
                ("text", Value::String(String::new())),
            ]),
        )?;
    }
    let mut blocks: Vec<serde_json::Value> = world.socket.rows("blocks")?;
    blocks.sort_by(|a, b| {
        a["_creationTime"]
            .as_f64()
            .partial_cmp(&b["_creationTime"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let block = |at: usize| -> Result<Value, String> {
        blocks
            .get(at)
            .and_then(|row| row["_id"].as_str())
            .map(|id| Value::String(id.to_owned()))
            .ok_or_else(|| format!("the deployment holds {} blocks", blocks.len()))
    };
    let held = [block(0)?, block(1)?];
    Ok((world, held))
}

#[expect(
    clippy::too_many_lines,
    reason = "one depth: typed offline, returned, every push and settle tallied"
)]
fn spaced(pack: &str, program: &str, dir: &Path, depth: u64) -> Result<Spaced, String> {
    let dir = dir.join(depth.to_string());
    let (mut world, blocks) = space(pack, program, &dir)?;
    let ran = (|| -> Result<Spaced, String> {
        for at in 0..2 {
            world.network(at, false)?;
        }
        for (at, block) in blocks.iter().enumerate() {
            let peer = world.peers.get_mut(at).ok_or("no such device")?;
            let mut shown = String::new();
            for _ in 0..depth {
                let typed = format!("{shown}z");
                peer.driven.call(
                    CallKind::Mutation,
                    "blocks:type",
                    &object(&[
                        ("id", block.clone()),
                        ("text", Value::String(typed.clone())),
                        ("base", Value::String(shown)),
                    ]),
                )?;
                shown = typed;
            }
        }
        let pushed = world.socket.pushes()?.len();
        let settled = world.socket.settles()?.len();
        for peer in &mut world.peers {
            peer.online = true;
            peer.driven
                .drive(vec![CoreInput::Network { online: true }])?;
        }
        world.settle_within(ROUNDS)?;
        let mut out = Spaced {
            depth,
            fewest: (u64::MAX, u64::MAX),
            ..Spaced::default()
        };
        for push in world.socket.pushes()?.get(pushed..).unwrap_or_default() {
            out.pushes += 1;
            out.sent += count(&push["sent"]);
            out.read += count(&push["read"]);
            out.written += count(&push["written"]);
            tables(&mut out.tables, &push["tabled"]);
            components(&mut out.reads, &push["reads"]);
            components(&mut out.components, &push["components"]);
            let called = components(&mut out.crossed, &push["crossed"]);
            out.most.0 = out.most.0.max(called);
            out.fewest.0 = out.fewest.0.min(called);
            let mut met = false;
            for (pair, kind) in [("push-push", "push"), ("push-settle", "settle")] {
                for read in push[kind].as_array().into_iter().flatten() {
                    met = true;
                    *out.conflicts
                        .entry(format!("{pair} {}", read.as_str().unwrap_or("?")))
                        .or_default() += 1;
                }
            }
            out.conflicted += u64::from(met);
            for (segment, ms) in push["segments"].as_object().into_iter().flatten() {
                *out.segments.entry(segment.clone()).or_default() += ms.as_f64().unwrap_or(0.0);
            }
        }
        for settle in world.socket.settles()?.get(settled..).unwrap_or_default() {
            let name = settle["name"].as_str().unwrap_or("?");
            *out.jobs.entry(name.to_owned()).or_default() += 1;
            if !name.starts_with(SETTLE) {
                continue;
            }
            out.settles += 1;
            components(&mut out.settle_reads, &settle["reads"]);
            out.settled.0 += count(&settle["read"]);
            out.settled.1 += count(&settle["written"]);
            tables(&mut out.settle_tables, &settle["tabled"]);
            components(&mut out.settle_components, &settle["components"]);
            let called = components(&mut out.settle_crossed, &settle["crossed"]);
            out.most.1 = out.most.1.max(called);
            out.fewest.1 = out.fewest.1.min(called);
        }
        let expected = "z".repeat(usize::try_from(depth).unwrap_or(0));
        for (at, block) in blocks.iter().enumerate() {
            let row = world
                .socket
                .rows("blocks")?
                .into_iter()
                .find(|row| row["_id"].as_str() == block.as_str());
            let text = row
                .as_ref()
                .and_then(|row| row["content"]["text"].as_str())
                .unwrap_or("");
            if text != expected {
                out.failures.push(format!(
                    "member {at}'s block holds {} of {depth} keystrokes",
                    text.chars().count()
                ));
            }
        }
        out.failures.extend(
            world
                .socket
                .failed
                .iter()
                .map(|failed| format!("{failed:?}")),
        );
        for peer in &world.peers {
            out.failures.extend(peer.traces.iter().cloned());
        }
        Ok(out)
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// F1: Alice types into her block, online, while Bob, who typed into it once so his device holds
/// its fields, follows it: the bytes the deployment hands Bob a keystroke, by the request's kind,
/// once her text holds `length` chars.
fn followed(
    pack: &str,
    program: &str,
    dir: &Path,
    length: usize,
) -> Result<BTreeMap<String, f64>, String> {
    let dir = dir.join(format!("followed-{length}"));
    let (mut world, blocks) = space(pack, program, &dir)?;
    let ran = (|| -> Result<BTreeMap<String, f64>, String> {
        let [block, _] = &blocks;
        let mut shown = "y".repeat(length);
        world.call(
            0,
            CallKind::Mutation,
            "blocks:type",
            &object(&[
                ("id", block.clone()),
                ("text", Value::String(shown.clone())),
                ("base", Value::String(String::new())),
            ]),
        )?;
        world.settle()?;
        let typed = format!("{shown}b");
        world.call(
            1,
            CallKind::Mutation,
            "blocks:type",
            &object(&[
                ("id", block.clone()),
                ("text", Value::String(typed.clone())),
                ("base", Value::String(shown)),
            ]),
        )?;
        world.settle()?;
        shown = typed;
        let before = world.socket.handed(BOB)?;
        for _ in 0..FOLLOWED {
            let typed = format!("{shown}z");
            world.call(
                0,
                CallKind::Mutation,
                "blocks:type",
                &object(&[
                    ("id", block.clone()),
                    ("text", Value::String(typed.clone())),
                    ("base", Value::String(shown)),
                ]),
            )?;
            world.settle()?;
            shown = typed;
        }
        let after = world.socket.handed(BOB)?;
        #[expect(clippy::cast_precision_loss, reason = "bytes of a bench run")]
        Ok(after
            .into_iter()
            .map(|(kind, bytes)| {
                let moved = bytes - before.get(&kind).copied().unwrap_or(0);
                (kind, moved as f64 / FOLLOWED as f64)
            })
            .filter(|(_, bytes)| *bytes > 0.0)
            .collect())
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

fn per(count: u64, of: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of a bench run, far below 2^52"
    )]
    let ratio = count as f64 / of.max(1) as f64;
    (ratio * 10.0).round() / 10.0
}

fn split(tables: &BTreeMap<String, (u64, u64)>, of: u64) -> serde_json::Value {
    let mut sorted: Vec<_> = tables.iter().collect();
    sorted.sort_by_key(|(_, (read, written))| std::cmp::Reverse(read + written));
    serde_json::Value::Array(
        sorted
            .into_iter()
            .map(|(table, (read, written))| {
                serde_json::json!({ "table": table, "read": per(*read, of), "written": per(*written, of) })
            })
            .collect(),
    )
}

/// The five functions whose calls read the most, a keystroke's share, most first.
fn top(reads: &BTreeMap<String, u64>, of: u64) -> serde_json::Value {
    let mut sorted: Vec<_> = reads.iter().collect();
    sorted.sort_by_key(|(_, read)| std::cmp::Reverse(**read));
    serde_json::Value::Array(
        sorted
            .into_iter()
            .take(5)
            .map(|(name, read)| serde_json::json!({ "call": name, "read": per(*read, of) }))
            .collect(),
    )
}

/// F1 at each of [`LENGTHS`], printed: whether the landing bytes a keystroke stay within 1.6x of
/// the shorter text's at the longer.
fn follows(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let held = |handed: &BTreeMap<String, f64>| -> f64 {
        handed
            .iter()
            .filter(|(kind, _)| LANDINGS.contains(&kind.as_str()))
            .map(|(_, bytes)| bytes)
            .sum()
    };
    let mut measured = Vec::new();
    for length in LENGTHS {
        let handed = followed(pack, program, dir, length)?;
        println!(
            "followed {}",
            serde_json::json!({ "length": length, "keystrokes": FOLLOWED, "landing bytes a keystroke": held(&handed), "bytes by kind a keystroke": handed })
        );
        measured.push(held(&handed));
    }
    Ok(matches!(measured.as_slice(), [one, ten] if *ten <= 1.6 * *one))
}

/// F3, in a fresh world: Alice's second device, approved by its request, watches the page list
/// (`pages:list`, a page at a time, as the demo's sidebar does) of a private space her first device
/// made after, whose titles are sealed; the deployment resets the second device's socket and
/// refuses the next while its network stays up, and the first, online, creates a page: its frame
/// crosses the link and the second device's list, answering from its store as a device whose
/// socket is lost does, shows it, never a loading or refused list (sync/status.yaml, States;
/// queries/watches.yaml, Connected, Online; sync/peers.yaml, Room). Before it, the first device,
/// holding its space list, makes the space, sees it listed, seals its name once it holds the
/// name row, and has a plain block and a plain title refused SEALED (fields/sealed.yaml, Unkeyed,
/// Blind).
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the approval, the space, the cut and its checks"
)]
fn cut(pack: &str, program: &str, dir: &Path) -> Result<(bool, bool), String> {
    let dir = dir.join("cut");
    let mut world = World {
        socket: Socket::serving(program, "notes")?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    for (name, session) in [("first", 1), ("second", 3)] {
        let mut peer = Peer::new("alice", session, Driven::apart(pack, &dir.join(name))?);
        peer.token = token("alice");
        peer.boot()?;
        world.peers.push(peer);
        world.settle()?;
    }
    let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let asked = state
        .get("request")
        .and_then(Value::as_str)
        .ok_or("the second device shows no request")?
        .to_owned();
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(asked))]),
    )?;
    // The device lists its spaces as each client's space list does, before it makes one.
    let first = world.peers.first_mut().ok_or("no such device")?;
    let provider = first.provider;
    first.driven.published = Some(Vec::new());
    first.driven.drive(vec![CoreInput::Watch {
        watch: SPACES,
        provider,
        request: request(
            CallKind::Query,
            "spaces:list",
            &object(&[(
                "paginationOpts",
                object(&[("numItems", Value::Float64(32.0)), ("cursor", Value::Null)]),
            )]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    let created = world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("private".to_owned())),
            ("name", Value::String(String::new())),
        ]),
    )?;
    if created.as_str().is_none() {
        return Err("spaces:create answered no space".to_owned());
    }
    let space = id(&mut world.socket, "spaces", 0)?;
    // The new space in the list the device holds, as its last publication shows it.
    let listed = world
        .peers
        .first()
        .and_then(|first| first.driven.published.as_ref())
        .and_then(|published| {
            published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(&SPACES))
        })
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .and_then(|shown| match shown.get("page") {
            Some(Value::Array(page)) => Some(page.len()),
            _ => None,
        });
    // The name is sealed by the call after the create, once the space's keyring stands, on a
    // device holding the rows `seal` reads: its membership, in the list, and its name row.
    let first = world.peers.first_mut().ok_or("no such device")?;
    let provider = first.provider;
    first.driven.drive(vec![CoreInput::Watch {
        watch: NAMED,
        provider,
        request: request(
            CallKind::Query,
            "spaces:name",
            &object(&[("id", space.clone())]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    let named = world.call(
        0,
        CallKind::Mutation,
        "spaces:seal",
        &object(&[
            ("space", space.clone()),
            ("sealed", Value::String("Journal".to_owned())),
        ]),
    );
    let rows: Vec<serde_json::Value> = world.socket.rows("names")?;
    let first = world.peers.first_mut().ok_or("no such device")?;
    let provider = first.provider;
    first.driven.drive(vec![CoreInput::Watch {
        watch: SPACE,
        provider,
        request: request(
            CallKind::Query,
            "spaces:get",
            &object(&[("id", space.clone())]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    let name_sealed =
        named.is_ok() && !rows.is_empty() && rows.iter().all(|row| row.get("sealed").is_some());
    let page = |world: &mut World, title: &str| {
        world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(String::new())),
                ("sealed", Value::String(title.to_owned())),
            ]),
        )
    };
    let first = page(&mut world, "First")?;
    // A device that took the space for shared writes plaintext; the handlers refuse it SEALED,
    // whatever the device believed (docs/spec/fields/sealed.yaml, Blind).
    let plain = [
        world.call(
            0,
            CallKind::Mutation,
            "blocks:insert",
            &object(&[
                ("space", space.clone()),
                ("page", first.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("type", Value::String("paragraph".to_owned())),
                ("props", object(&[])),
                ("text", Value::String("Sealed line".to_owned())),
            ]),
        ),
        world.call(
            0,
            CallKind::Mutation,
            "pages:editTitle",
            &object(&[
                ("id", first),
                ("title", Value::String("Secret page".to_owned())),
            ]),
        ),
    ];
    let refused = plain.iter().all(|written| {
        written
            .as_ref()
            .is_err_and(|error| error.contains("SEALED"))
    });
    let second = world.peers.get_mut(1).ok_or("no such device")?;
    let provider = second.provider;
    second.driven.published = Some(Vec::new());
    second.driven.drive(vec![
        CoreInput::Watch {
            watch: SPACE,
            provider,
            request: request(
                CallKind::Query,
                "spaces:get",
                &object(&[("id", space.clone())]),
            ),
            hosted: true,
        },
        CoreInput::Watch {
            watch: LISTED,
            provider,
            request: request(
                CallKind::Query,
                "pages:list",
                &object(&[
                    ("space", space.clone()),
                    (
                        "paginationOpts",
                        object(&[("numItems", Value::Float64(64.0)), ("cursor", Value::Null)]),
                    ),
                ]),
            ),
            hosted: true,
        },
    ])?;
    world.settle()?;
    // The core numbers its own watches: the one this host's `LISTED` subscribes to.
    let own = world
        .peers
        .get(1)
        .and_then(|second| second.driven.published.as_ref())
        .and_then(|published| {
            published
                .iter()
                .find(|publication| publication.subscribers.contains(&LISTED))
                .map(|publication| publication.watch)
        })
        .ok_or("the second device's list was never published")?;
    // The last publication, a loading or refused one among them: what the list shows now.
    let titles = |world: &World| -> Result<Vec<String>, String> {
        let last = world
            .peers
            .get(1)
            .and_then(|second| second.driven.published.as_ref())
            .and_then(|published| {
                published
                    .iter()
                    .rev()
                    .find(|publication| publication.watch == own)
            })
            .ok_or("unpublished")?;
        let shown = match &last.answer {
            Some(CoreAnswer::Returned { value }) => {
                Value::decode(value).map_err(|_| "undecodable".to_owned())?
            }
            Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
                return Err(format!(
                    "{} {}",
                    failure.code.as_deref().unwrap_or("uncoded"),
                    failure.message
                ));
            }
            _ => return Err("loading".to_owned()),
        };
        let Some(Value::Array(page)) = shown.get("page") else {
            return Err("no page".to_owned());
        };
        Ok(page
            .iter()
            .map(|row| {
                row.get("sealed")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_owned()
            })
            .collect())
    };
    let before = titles(&world);
    let seated = world.peers.get(1).map_or(0, |second| second.seats.len());
    world.refuse(1, true)?;
    let sent = world.sent.get(&(0, 1)).copied().unwrap_or(0);
    let wrote = page(&mut world, "Next");
    let crossed = world.sent.get(&(0, 1)).copied().unwrap_or(0) - sent;
    let after = titles(&world);
    let held = wrote.is_ok()
        && crossed > 0
        && after
            .as_ref()
            .is_ok_and(|titles| titles.iter().any(|title| title == "Next"));
    println!(
        "cut {}",
        serde_json::json!({
            "spaces listed after create": listed,
            "name sealed": { "call": named.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()), "deployment rows": rows },
            "plain writes": plain.iter().map(|written| written.as_ref().map_or_else(Clone::clone, |_| "written".to_owned())).collect::<Vec<_>>(),
            "online": before,
            "rooms seated": seated,
            "created": wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            "bytes crossed": crossed,
            "second shows": after,
            "its reach": world.peers.get(1).map_or("", |second| second.reach.as_str()),
        })
    );
    Ok((held, listed == Some(1) && name_sealed && refused))
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale spaced <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/spaced"),
        PathBuf::from,
    );
    let mut measured = Vec::new();
    for depth in DEPTHS {
        match spaced(pack, program, &dir, depth) {
            Ok(spaced) => measured.push(spaced),
            Err(error) => {
                eprintln!("spaced {depth}: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    let follows_flat = match follows(pack, program, &dir) {
        Ok(flat) => flat,
        Err(error) => {
            eprintln!("followed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (shown, sealed) = match cut(pack, program, &dir) {
        Ok(cut) => cut,
        Err(error) => {
            eprintln!("cut: {error}");
            return ExitCode::FAILURE;
        }
    };
    std::fs::remove_dir_all(&dir).ok();
    #[expect(clippy::cast_precision_loss, reason = "a handful of named documents")]
    let bar = (
        1.6 * PLAIN.0 + SPEC_READ.len() as f64,
        1.6 * PLAIN.1 + SPEC_WRITTEN.len() as f64,
    );
    let (mut documents, mut conflicts, mut calls, mut landed) = (true, true, true, true);
    for spaced in &measured {
        let keystrokes = 2 * spaced.depth;
        let read = per(spaced.read, keystrokes);
        let written = per(spaced.written, keystrokes);
        documents &= read <= bar.0 && written <= bar.1;
        conflicts &= spaced.conflicted == 0;
        calls &= spaced.pushes > 0
            && spaced.most.0 == 1
            && spaced.fewest.0 == 1
            && (spaced.settles == 0 || (spaced.most.1 == 1 && spaced.fewest.1 == 1));
        landed &= spaced.failures.is_empty();
        println!(
            "spaced {}",
            serde_json::json!({
                "depth": spaced.depth,
                "keystrokes": keystrokes,
                "pushes": spaced.pushes,
                "records a push": per(spaced.sent, spaced.pushes),
                "read a keystroke": read,
                "written a keystroke": written,
                "read a push": per(spaced.read, spaced.pushes),
                "written a push": per(spaced.written, spaced.pushes),
                "bar a keystroke": { "read": bar.0, "written": bar.1, "plain": PLAIN, "spec read": SPEC_READ, "spec written": SPEC_WRITTEN },
                "push tables a keystroke": split(&spaced.tables, keystrokes),
                "component calls a push": { "most": spaced.most.0, "fewest": spaced.fewest.0, "by name": spaced.crossed, "nested included": spaced.components },
                "settles": spaced.settles,
                "settle read, written a keystroke": [per(spaced.settled.0, keystrokes), per(spaced.settled.1, keystrokes)],
                "settle tables a keystroke": split(&spaced.settle_tables, keystrokes),
                "push reads by call a keystroke": top(&spaced.reads, keystrokes),
                "settle reads by call a keystroke": top(&spaced.settle_reads, keystrokes),
                "jobs": spaced.jobs,
                "component calls a settle": { "most": spaced.most.1, "fewest": if spaced.settles == 0 { 0 } else { spaced.fewest.1 }, "by name": spaced.settle_crossed, "nested included": spaced.settle_components },
                "conflicted pushes": spaced.conflicted,
                "conflicts": spaced.conflicts,
                "push segments ms (wall, in process)": spaced.segments.iter().map(|(name, ms)| (name.clone(), (ms * 10.0).round() / 10.0)).collect::<BTreeMap<_, _>>(),
                "failures": spaced.failures.iter().take(3).collect::<Vec<_>>(),
            })
        );
    }
    for (gate, pass) in [
        (DOCUMENTS, documents),
        (CONFLICTS, conflicts),
        (CALLS, calls),
        (LANDED, landed),
        (FOLLOWS, follows_flat),
        (CUT, shown),
        (SEALED, sealed),
    ] {
        println!("gate {}", serde_json::json!({ "gate": gate, "pass": pass }));
    }
    if documents && conflicts && calls && landed && shown && sealed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
