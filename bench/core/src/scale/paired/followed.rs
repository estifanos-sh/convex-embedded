//! `followed <notes pack> <socket> [dir]`: a device's follow reads track the rows its held queries
//! return, never the rows it created (docs/spec/sync/driver.yaml, Follow).
//!
//! Alice holds the first page of one space's `pages:list`, three pages she made, and creates pages
//! into a second space whose list she does not hold, each `pages:create` settled before the next.
//! Every page inserts three rows with collaborative fields (`pages`, `meta`, `orders`). Gated: the
//! `follow` reads the device holds open once 100 pages are created are no more than once 10 are,
//! so a created row no held query returns and no write waits on is let go (Left). Alice then
//! reopens and holds the first space's list again and, once it lands, the second's: a list's rows
//! land by their pages, so none follows (fields/log.yaml, Followed).
//!
//! In a shared space, Bob types into a page's two blocks in one turn, which follow in one read, and
//! into the first three times more: no row is named by two of his open follows, so a row that
//! re-follows leaves the read it shared and that read reruns no more for it (Follow). Typed again
//! with the second row's capabilities forged, the shared read answers: that row refused alone and
//! its sibling answered (fields/feeds.yaml, `CapabilityRefused`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreInput, Stand};
use value::Value;

use super::spaced::id;
use super::{Driven, Peer, Socket, World, object, request, token};

const LIST: u32 = 40;
const REOPENED: u32 = 41;
const HELD: u32 = 8;
/// The pages of the held space, all within its list's first page.
const HELD_PAGES: u64 = 3;
const SAMPLES: [usize; 2] = [10, 100];

/// Bob's edits of the first block after the two are typed together.
const EDITS: usize = 3;

/// The `follow` reads open, each by its query id with the row ids it names.
type Open = BTreeMap<u64, Vec<String>>;

/// Each sample's creates and the follow reads open.
type Counted = Vec<(usize, Open)>;

/// The `follow` reads open on the socket after the frames the core sent: each `ModifyQuerySet`
/// add of an `embedded:pull` whose request is a follow, less each removal, a `Connect` starting
/// the set over. Beside them, over every frame, the reads added, the most rows one read named and
/// the most rows two open reads named at once.
fn open(heard: &[String]) -> (Open, [usize; 3]) {
    let mut open = Open::new();
    let (mut added, mut widest, mut doubled) = (0, 0, 0);
    for text in heard {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        match frame["type"].as_str() {
            Some("Connect") => open.clear(),
            Some("ModifyQuerySet") => {
                for change in frame["modifications"].as_array().into_iter().flatten() {
                    let Some(query) = change["queryId"].as_u64() else {
                        continue;
                    };
                    let request = &change["args"][0]["request"];
                    match change["type"].as_str() {
                        Some("Add") if request["kind"] == "follow" => {
                            let rows = request["rows"].as_array().into_iter().flatten();
                            let ids: Vec<String> = rows
                                .filter_map(|row| row["rowId"].as_str())
                                .map(str::to_owned)
                                .collect();
                            added += 1;
                            widest = widest.max(ids.len());
                            open.insert(query, ids);
                        }
                        Some("Remove") => {
                            open.remove(&query);
                        }
                        _ => {}
                    }
                }
                let now = named(&open).values().filter(|reads| **reads > 1).count();
                doubled = doubled.max(now);
            }
            _ => {}
        }
    }
    (open, [added, widest, doubled])
}

/// The rows the open `follow` reads name, each with the number of reads naming it.
fn named(open: &Open) -> BTreeMap<&str, u64> {
    let mut named = BTreeMap::new();
    for id in open.values().flatten() {
        *named.entry(id.as_str()).or_default() += 1;
    }
    named
}

fn followed(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World {
        socket: Socket::serving(program, "notes", 0)?,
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
    world.socket.heard = Some(Vec::new());
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let mut spaces = Vec::new();
    for (at, name) in ["Held", "Other"].into_iter().enumerate() {
        world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[
                ("kind", Value::String("private".to_owned())),
                ("name", Value::String(name.to_owned())),
            ]),
        )?;
        spaces.push(id(&mut world.socket, "spaces", at)?);
    }
    let [space, other] = <[Value; 2]>::try_from(spaces).map_err(|_| "two spaces")?;
    for held in 0..HELD_PAGES {
        create(&mut world, &space, &format!("Held {held}"))?;
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    let opts = object(&[
        ("numItems", Value::Float64(f64::from(HELD))),
        ("cursor", Value::Null),
    ]);
    peer.driven.drive(vec![CoreInput::Watch {
        watch: LIST,
        provider,
        request: request(
            CallKind::Query,
            "pages:list",
            &object(&[("space", space.clone()), ("paginationOpts", opts)]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    let mut counted = Vec::new();
    let mut created = 0;
    for sample in SAMPLES {
        while created < sample {
            created += 1;
            create(&mut world, &other, &format!("Page {created}"))?;
        }
        world.settle()?;
        counted.push((
            sample,
            open(world.socket.heard.as_deref().unwrap_or_default()).0,
        ));
    }
    world.restart_between(0, true, &|_| Ok(()))?;
    for (watch, listed) in [(LIST, &space), (REOPENED, &other)] {
        let peer = world.peers.first_mut().ok_or("no device")?;
        let provider = peer.provider;
        let opts = object(&[
            ("numItems", Value::Float64(f64::from(HELD))),
            ("cursor", Value::Null),
        ]);
        peer.driven.drive(vec![CoreInput::Watch {
            watch,
            provider,
            request: request(
                CallKind::Query,
                "pages:list",
                &object(&[("space", listed.clone()), ("paginationOpts", opts)]),
            ),
            hosted: true,
        }])?;
        world.settle()?;
    }
    counted.push((
        created,
        open(world.socket.heard.as_deref().unwrap_or_default()).0,
    ));
    Ok(counted)
}

/// Bob's follow reads over his edits of a shared page's two blocks, typed in one turn and the
/// first then [`EDITS`] times more: the reads added, the most rows one read named and the most two
/// open reads named at once.
fn shared(pack: &str, program: &str, dir: &Path) -> Result<[usize; 3], String> {
    let (mut world, space, blocks) = super::spaced::space(pack, program, &dir.join("shared"), 0)?;
    let ran = (|| -> Result<[usize; 3], String> {
        world.socket.heard = Some(Vec::new());
        world.socket.hearing = Some(super::spaced::BOB);
        let bob = world.peers.get_mut(1).ok_or("no second device")?;
        let mut typed = Vec::with_capacity(blocks.len());
        for block in &blocks {
            typed.push(CoreInput::Call {
                call: bob.driven.next_call(),
                request: CallRequest {
                    stand: Stand::Provider {
                        provider: bob.provider,
                    },
                    ..request(
                        CallKind::Mutation,
                        "blocks:type",
                        &typing(&space, block, "", "b"),
                    )
                },
            });
        }
        bob.driven.drive(typed)?;
        world.settle()?;
        let [first, _] = &blocks;
        let mut shown = "b".to_owned();
        for _ in 0..EDITS {
            world.call(
                1,
                CallKind::Mutation,
                "blocks:type",
                &typing(&space, first, &shown, "e"),
            )?;
            shown.push('e');
        }
        Ok(open(world.socket.heard.as_deref().unwrap_or_default()).1)
    })();
    world.socket.close();
    ran
}

/// Bob's two blocks typed in one turn with the shared follow's second row's capabilities forged:
/// the follow reads the deployment failed whole, the rows it refused alone and the rows answered
/// beside a refused one.
fn forged(pack: &str, program: &str, dir: &Path) -> Result<[usize; 3], String> {
    let (mut world, space, blocks) = super::spaced::space(pack, program, &dir.join("forged"), 0)?;
    let ran = (|| -> Result<[usize; 3], String> {
        world.socket.heard = Some(Vec::new());
        world.socket.hearing = Some(super::spaced::BOB);
        world.socket.forging = true;
        let bob = world.peers.get_mut(1).ok_or("no second device")?;
        let mut typed = Vec::with_capacity(blocks.len());
        for block in &blocks {
            typed.push(CoreInput::Call {
                call: bob.driven.next_call(),
                request: CallRequest {
                    stand: Stand::Provider {
                        provider: bob.provider,
                    },
                    ..request(
                        CallKind::Mutation,
                        "blocks:type",
                        &typing(&space, block, "", "f"),
                    )
                },
            });
        }
        bob.driven.drive(typed)?;
        world.settle()?;
        world.socket.forging = false;
        Ok(answered(world.socket.heard.as_deref().unwrap_or_default()))
    })();
    world.socket.close();
    ran
}

/// Over `heard`, the `follow` reads failed whole, their rows refused alone, and the rows answered
/// in an answer that refused another.
fn answered(heard: &[String]) -> [usize; 3] {
    let mut follows = BTreeSet::new();
    let (mut failed, mut refused, mut beside) = (0, 0, 0);
    for text in heard {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        for change in frame["modifications"].as_array().into_iter().flatten() {
            let Some(query) = change["queryId"].as_u64() else {
                continue;
            };
            match change["type"].as_str() {
                Some("Add") if change["args"][0]["request"]["kind"] == "follow" => {
                    follows.insert(query);
                }
                Some("QueryFailed") if follows.contains(&query) => failed += 1,
                Some("QueryUpdated") if follows.contains(&query) => {
                    let rows = change["value"]["follow"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let denies = |row: &serde_json::Value| {
                        row.as_array()
                            .into_iter()
                            .flatten()
                            .any(|field| field["kind"] == "refused")
                    };
                    let alone = rows.iter().filter(|row| denies(row)).count();
                    refused += alone;
                    if alone > 0 {
                        beside += rows.len() - alone;
                    }
                }
                _ => {}
            }
        }
    }
    [failed, refused, beside]
}

/// `blocks:type`'s arguments typing `typed` after `base`.
fn typing(space: &Value, block: &Value, base: &str, typed: &str) -> Value {
    object(&[
        ("space", space.clone()),
        ("block", block.clone()),
        ("text", Value::String(format!("{base}{typed}"))),
        ("base", Value::String(base.to_owned())),
    ])
}

fn create(world: &mut World, space: &Value, title: &str) -> Result<(), String> {
    world.call(
        0,
        CallKind::Mutation,
        "pages:create",
        &object(&[
            ("space", space.clone()),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", Value::String(title.to_owned())),
        ]),
    )?;
    Ok(())
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale followed <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/followed"),
        PathBuf::from,
    );
    let outcome = followed(pack, program, &dir).and_then(|counted| {
        Ok((
            counted,
            shared(pack, program, &dir)?,
            forged(pack, program, &dir)?,
        ))
    });
    std::fs::remove_dir_all(&dir).ok();
    let (counted, edited, [failed, refused, beside]) = match outcome {
        Ok(counted) => counted,
        Err(error) => {
            eprintln!("RED followed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let total = |open: &Open| open.len();
    let rows = |open: &Open| named(open).len();
    for (created, open) in &counted {
        println!(
            "followed {}",
            serde_json::json!({ "created": created, "held pages": HELD_PAGES, "open follows": total(open), "followed rows": rows(open) })
        );
    }
    let [added, widest, doubled] = edited;
    println!(
        "followed {}",
        serde_json::json!({ "block edits": EDITS, "follow reads added": added, "most rows one read named": widest, "most rows two open reads named": doubled })
    );
    let steady = matches!(counted.as_slice(), [(_, few), (_, many), ..] if rows(many) <= rows(few));
    let reopened = matches!(counted.as_slice(), [.., (_, after)] if rows(after) == 0);
    let single = widest > 1 && doubled == 0;
    println!(
        "followed {}",
        serde_json::json!({ "forged": "the shared follow's second row", "follows failed whole": failed, "rows refused alone": refused, "rows answered beside a refused one": beside })
    );
    let alone = failed == 0 && refused >= 1 && beside >= 1;
    let pass = steady && reopened && single && alone;
    println!(
        "gate {}",
        serde_json::json!({ "gate": "the follow reads a device holds open track the rows its held queries return, not the rows it created, a reopened device follows none of the rows its lists return, a re-followed row leaves its page's read, and one row's refused capability refuses that row alone (sync/driver.yaml, Follow; fields/feeds.yaml, CapabilityRefused)", "pass": pass })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "RED followed: open follows stayed steady with creates: {steady}; a reopen followed no returned row: {reopened}; a shared read formed ({widest} rows) and no row two open follows named after its edits ({doubled}): {single}; a forged row refused alone ({failed} failed whole, {refused} refused, {beside} answered beside): {alone}"
        );
        ExitCode::FAILURE
    }
}
