//! `followed <notes pack> <socket> [dir]`: a device's follow reads track the rows its held queries
//! return, never the rows it created (docs/spec/sync/driver.yaml, Follow).
//!
//! Alice holds the first page of one space's `pages:list`, three pages she made, and creates pages
//! into a second space whose list she does not hold, each `pages:create` settled before the next.
//! Every page inserts three rows with collaborative fields (`pages`, `meta`, `orders`). Gated: the
//! `follow` reads the device holds open once 100 pages are created are no more than once 10 are,
//! so a created row no held query returns and no write waits on is let go (Left). Alice then
//! reopens and holds the first space's list again and, once it lands, the second's: every row the
//! two lists return follows (Returned), the rows she held before the reopen as the rest.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::spaced::id;
use super::{Driven, Peer, Socket, World, object, request, token};

const LIST: u32 = 40;
const REOPENED: u32 = 41;
const HELD: u32 = 8;
/// The pages of the held space, all within its list's first page.
const HELD_PAGES: u64 = 3;
const SAMPLES: [usize; 2] = [10, 100];

/// Each sample's creates and the follow reads open by table.
type Counted = Vec<(usize, BTreeMap<String, u64>)>;

/// The `follow` reads open on the socket after the frames the core sent: each `ModifyQuerySet`
/// add of an `embedded:pull` whose request is a follow, less each removal, a `Connect` starting
/// the set over.
fn open(heard: &[String]) -> BTreeMap<String, u64> {
    let mut open: BTreeMap<u64, String> = BTreeMap::new();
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
                            let table = request["table"].as_str().unwrap_or("").to_owned();
                            open.insert(query, table);
                        }
                        Some("Remove") => {
                            open.remove(&query);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let mut by_table = BTreeMap::new();
    for table in open.into_values() {
        *by_table.entry(table).or_default() += 1;
    }
    by_table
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
            open(world.socket.heard.as_deref().unwrap_or_default()),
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
        open(world.socket.heard.as_deref().unwrap_or_default()),
    ));
    Ok(counted)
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
    let outcome = followed(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let counted = match outcome {
        Ok(counted) => counted,
        Err(error) => {
            eprintln!("RED followed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let total = |tables: &BTreeMap<String, u64>| tables.values().sum::<u64>();
    for (created, tables) in &counted {
        println!(
            "followed {}",
            serde_json::json!({ "created": created, "held pages": HELD_PAGES, "open follows": total(tables), "by table": tables })
        );
    }
    let returned = HELD_PAGES + u64::from(HELD);
    let steady =
        matches!(counted.as_slice(), [(_, few), (_, many), ..] if total(many) <= total(few));
    let reopened = matches!(counted.as_slice(), [.., (_, after)] if total(after) == returned);
    let pass = steady && reopened;
    println!(
        "gate {}",
        serde_json::json!({ "gate": "the follow reads a device holds open track the rows its held queries return, not the rows it created, and a reopened device follows every row its lists return (sync/driver.yaml, Follow)", "pass": pass })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "RED followed: open follows stayed steady with creates: {steady}; a reopen followed every returned row: {reopened}"
        );
        ExitCode::FAILURE
    }
}
