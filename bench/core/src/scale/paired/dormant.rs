//! `dormant <pack> <socket> [dir]`: a reopened query's answers while a row it reads is held only by
//! a dormant page, over the bench application's deployment in process as `paired.rs` plays it.
//! Alice holds row 1 of a run on two watches, a list of the run and a view of the row; she
//! relaunches and opens the list alone, so the view's page is dormant, and the deployment deletes
//! the row, which the list's answer drops and the dormant page keeps (docs/spec/sync/pages.yaml,
//! Held). Offline she edits row 2, and relaunches online: until the list's first answer of the
//! session lands, its run reads the deleted row, so no answer of it may list the row
//! (docs/spec/queries/watches.yaml, Upgraded); the view's page, opened in the same turn, is awake
//! only once its own answer lands (docs/spec/sync/pages.yaml, `CatchUp`). A list that returns a
//! paginated query's page array is an ordinary answer, served whole once it lands
//! (docs/spec/queries/pagination.yaml, Unnamed).
//!
//! A row no page lists yet is its device's own word while the insert that made it is unreleased,
//! and nobody's once it is (Upgraded): `made`, a list shows each row its device inserts in the
//! insert's own turn though the insert before it was answered and no page past that landed;
//! `refused`, the same though the deployment refused a later write of the row before it;
//! `uncarried` and `released`, a row whose insert was released and which another client rewrote since shows in no
//! list as the device held it, though the device moves it into one.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::{Driven, Peer, Severs, World, object, request, token};
use crate::scale::scratch;

const LIST: u32 = 31;
const VIEW: u32 = 32;

/// What the list answered from the relaunch online on.
struct Listed {
    /// Answers of the list that showed the deleted row.
    stale: u64,
    /// The list's last answer once the world was quiet: the `n` and body of each row.
    last: Option<Vec<(f64, String)>>,
}

fn rows(answer: &CoreAnswer) -> Option<Vec<(f64, String)>> {
    let CoreAnswer::Returned { value } = answer else {
        return None;
    };
    let value = Value::decode(value).ok()?;
    let rows = match &value {
        Value::Array(rows) => rows,
        Value::Object(_) => value.get("rows")?.as_array()?,
        _ => return None,
    };
    Some(
        rows.iter()
            .filter_map(|row| {
                let Value::Float64(n) = row.get("n")? else {
                    return None;
                };
                let body = row.get("body")?.as_str()?.to_owned();
                Some((*n, body))
            })
            .collect(),
    )
}

fn watched(world: &mut World, inputs: Vec<(u32, &str, Value)>) -> Result<(), String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    peer.driven.drive(
        inputs
            .into_iter()
            .map(|(watch, name, args)| CoreInput::Watch {
                watch,
                provider,
                request: request(CallKind::Query, name, &args),
                hosted: true,
            })
            .collect(),
    )
}

/// The deployment moves row `from` of the run to `to`.
fn shifted(world: &mut World, from: u32, to: u32) -> Result<(), String> {
    world.socket.write(
        "reads:shift",
        &serde_json::json!({ "run": "dormant", "from": from, "to": to }),
    )?;
    world.settle()
}

fn relaunched(world: &mut World, online: bool) -> Result<(), String> {
    world.relaunched(0, online, &mut |mut driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })
}

fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
    list: &str,
    roused: bool,
) -> Result<Listed, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let run = || Value::String("dormant".to_owned());
    let stale = world.socket.write(
        "reads:insert",
        &serde_json::json!({ "run": "dormant", "n": 1, "body": "x" }),
    )?;
    world.socket.write(
        "reads:insert",
        &serde_json::json!({ "run": "dormant", "n": 2, "body": "y" }),
    )?;
    let stale = stale
        .as_str()
        .ok_or("the insert returned no id")?
        .to_owned();
    let listing = || (LIST, list, object(&[("run", run())]));
    let viewing = || {
        (
            VIEW,
            "reads:row",
            object(&[("id", Value::String(stale.clone()))]),
        )
    };
    watched(&mut world, vec![listing(), viewing()])?;
    world.settle()?;
    relaunched(&mut world, true)?;
    watched(&mut world, vec![listing()])?;
    world.settle()?;
    shifted(&mut world, 1, 50)?;
    world.network(0, false)?;
    world.loaded(
        0,
        CallKind::Mutation,
        "reads:bump",
        &object(&[
            ("run", run()),
            ("n", Value::Float64(2.0)),
            ("body", Value::String("edited".to_owned())),
        ]),
    )?;
    relaunched(&mut world, true)?;
    let from = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .map_or(0, Vec::len);
    let mut opened = vec![listing()];
    if roused {
        opened.insert(0, viewing());
    }
    watched(&mut world, opened)?;
    world.settle()?;
    world.socket.close();
    let answers: Vec<Vec<(f64, String)>> = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flat_map(|published| published.iter().skip(from))
        .filter(|publication| publication.subscribers.contains(&LIST))
        .filter_map(|publication| publication.answer.as_ref().and_then(rows))
        .collect();
    Ok(Listed {
        stale: answers
            .iter()
            .filter(|rows| rows.iter().any(|(_, body)| body == "x"))
            .count() as u64,
        last: answers.last().cloned(),
    })
}

/// Every turn device 0 takes until it asks nothing, its socket carrying no `Transition`: its pushes
/// are answered and no page of its lands.
fn unlanded(world: &mut World) -> Result<(), String> {
    let session = world.peer(0)?.session;
    world.socket.stalled.insert(session);
    while world.serve(0)? {}
    Ok(())
}

/// Device 0 calls the mutation `name` in one turn, the world standing.
fn wrote(world: &mut World, name: &str, args: &Value) -> Result<(), String> {
    let peer = world.peer_mut(0)?;
    let (call, provider) = (peer.driven.next_call(), peer.provider);
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: binding::CallRequest {
            stand: binding::Stand::Provider { provider },
            ..request(CallKind::Mutation, name, args)
        },
    }])
}

/// The bodies of each answer the list was handed from `from` on.
fn bodies(world: &World, from: usize) -> Result<Vec<Vec<String>>, String> {
    Ok(world
        .peer(0)?
        .driven
        .published
        .iter()
        .flatten()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&LIST))
        .filter_map(|publication| publication.answer.as_ref().and_then(rows))
        .map(|rows| rows.into_iter().map(|(_, body)| body).collect())
        .collect())
}

fn inserted(n: f64, body: &str) -> Value {
    object(&[
        ("run", Value::String("dormant".to_owned())),
        ("n", Value::Float64(n)),
        ("body", Value::String(body.to_owned())),
    ])
}

/// The inserts whose own turn left the list without a row the device had inserted, each made once
/// the push of the one before was answered and no page had landed since.
fn made(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let run = object(&[("run", Value::String("dormant".to_owned()))]);
    watched(&mut world, vec![(LIST, "reads:under", run)])?;
    world.settle()?;
    let mut missed = 0;
    let mut wanted = Vec::new();
    for (n, body) in [(1.0, "x"), (2.0, "y"), (3.0, "z")] {
        wrote(&mut world, "reads:insert", &inserted(n, body))?;
        wanted.push(body.to_owned());
        missed += u64::from(bodies(&world, 0)?.last() != Some(&wanted));
        unlanded(&mut world)?;
    }
    world.socket.close();
    Ok(missed)
}

/// The lists that missed a row the device had inserted, once its insert was answered, no page had
/// landed since and the deployment refused the device's next write of it: the list of that write's
/// own turn, the one the refusal left, and the one the next insert's own turn answered.
fn refused(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let run = Value::String("dormant".to_owned());
    let gone = world.socket.write(
        "reads:insert",
        &serde_json::json!({ "run": "gone", "n": 1, "body": "gone" }),
    )?;
    let gone = gone.as_str().ok_or("the insert returned no id")?.to_owned();
    let viewed = object(&[("id", Value::String(gone.clone()))]);
    watched(
        &mut world,
        vec![
            (LIST, "reads:under", object(&[("run", run.clone())])),
            (VIEW, "reads:row", viewed),
        ],
    )?;
    world.settle()?;
    wrote(&mut world, "reads:insert", &inserted(0.0, "x"))?;
    unlanded(&mut world)?;
    world.socket.write(
        "reads:remove",
        &serde_json::json!({ "run": "gone", "n": 1 }),
    )?;
    let flip = object(&[("run", run), ("gone", Value::String(gone))]);
    wrote(&mut world, "reads:flip", &flip)?;
    let wrote_over = bodies(&world, 0)?.last() != Some(&vec!["off".to_owned()]);
    unlanded(&mut world)?;
    let left = bodies(&world, 0)?.last() != Some(&vec!["x".to_owned()]);
    wrote(&mut world, "reads:insert", &inserted(1.0, "y"))?;
    let next = bodies(&world, 0)?.last() != Some(&vec!["x".to_owned(), "y".to_owned()]);
    world.socket.close();
    Ok([wrote_over, left, next].into_iter().map(u64::from).sum())
}

/// The answers of a list that showed a row as its device last held it once another client had
/// rewritten it: the device inserts the row outside the list, the insert is released with no page
/// listing it, the other client rewrites it unseen, and the device moves it into the list, its push
/// answered and no page landed since.
fn released(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let run = object(&[("run", Value::String("dormant".to_owned()))]);
    watched(&mut world, vec![(LIST, "reads:under", run)])?;
    world.settle()?;
    wrote(&mut world, "reads:insert", &inserted(50.0, "x"))?;
    world.settle()?;
    rewritten(world)
}

/// The answers of the list that showed row 50 as the device held it: another client rewrites the row
/// unseen, and the device moves it into the list, its push answered and no page landed since.
fn rewritten(mut world: World) -> Result<u64, String> {
    world.socket.write(
        "reads:bump",
        &serde_json::json!({ "run": "dormant", "n": 50, "body": "another" }),
    )?;
    world.settle()?;
    let moved = object(&[
        ("run", Value::String("dormant".to_owned())),
        ("from", Value::Float64(50.0)),
        ("to", Value::Float64(5.0)),
    ]);
    wrote(&mut world, "reads:shift", &moved)?;
    unlanded(&mut world)?;
    let shown = bodies(&world, 0)?;
    let stored = world.socket.rows("reads")?;
    world.socket.close();
    if !(stored.iter()).any(|row| row["n"] == 5.0 && row["body"] == "another") {
        return Err(format!("the deployment holds {stored:?}"));
    }
    Ok((shown.iter())
        .filter(|bodies| bodies.iter().any(|body| body != "another"))
        .count() as u64)
}

/// The URL a sealed file's listing answers: `vaults:files` once the world is quiet.
fn url(answer: &CoreAnswer) -> Option<String> {
    let CoreAnswer::Returned { value } = answer else {
        return None;
    };
    Some(Value::decode(value).ok()?.get("url")?.as_str()?.to_owned())
}

/// As [`measured`], over a listing whose run also reads a sealed file's URL (`vaults:files`):
/// the list's answers once the deployment moved the row only the dormant page keeps, and the URL
/// its last answer names (docs/spec/fields/sealed.yaml, Served).
fn opened(pack: &str, program: &str, dir: &Path) -> Result<(Listed, Option<String>), String> {
    let world = filed(pack, program, dir)?;
    let answers: Vec<&CoreAnswer> = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&LIST))
        .filter_map(|publication| publication.answer.as_ref())
        .collect();
    let last = answers.last().and_then(|answer| rows(answer));
    let named = answers.last().and_then(|answer| url(answer));
    let listed = Listed {
        stale: u64::from(last.iter().flatten().any(|(_, body)| body == "x")),
        last,
    };
    world.socket.close();
    Ok((listed, named))
}

/// Whether the list's last answer names a URL.
fn linked(world: &World) -> bool {
    world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&LIST))
        .filter_map(|publication| publication.answer.as_ref())
        .next_back()
        .and_then(|answer| match answer {
            CoreAnswer::Returned { value } => Value::decode(value).ok(),
            _ => None,
        })
        .is_some_and(|value| value.as_str().is_some())
}

/// What `unlinked` counted: the reads of her own upload offline that answered nothing, and the
/// answers that still named its URL after her own delete.
struct Unlinked {
    unread: u64,
    named: u64,
}

/// Alice uploads a file, names it in a row, which binds the upload, and watches its URL; she goes
/// offline, reads the file's metadata and URL and
/// deletes it: the store holds her upload under either id, so each answers (docs/spec/storage/ids.md,
/// Files), and once she deleted it the watch names no URL (docs/spec/queries/watches.yaml,
/// `OwnWrites`).
fn unlinked(pack: &str, program: &str, dir: &Path) -> Result<Unlinked, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let upload = world.call(
        0,
        CallKind::Mutation,
        "vaults:generateUploadUrl",
        &object(&[]),
    )?;
    let upload = upload.as_str().ok_or("no upload URL")?.to_owned();
    let peer = world.peers.first_mut().ok_or("no device")?;
    let file = Value::String(peer.driven.uploaded(&upload, b"a file", "text/plain")?);
    world.call(
        0,
        CallKind::Mutation,
        "vaults:attach",
        &object(&[
            ("run", Value::String("unlinked".to_owned())),
            ("n", Value::Float64(0.0)),
            ("file", file.clone()),
        ]),
    )?;
    watched(
        &mut world,
        vec![(LIST, "vaults:link", object(&[("id", file.clone())]))],
    )?;
    world.settle()?;
    world.network(0, false)?;
    let stat = world
        .loaded(
            0,
            CallKind::Mutation,
            "vaults:stat",
            &object(&[("id", file.clone())]),
        )
        .ok()
        .flatten();
    let read = |field: &str| {
        stat.as_ref()
            .and_then(|stat| stat.get(field))
            .is_some_and(|value| !matches!(value, Value::Null))
    };
    let deleted = world
        .loaded(
            0,
            CallKind::Mutation,
            "vaults:unlink",
            &object(&[("id", file)]),
        )
        .is_ok_and(|answer| answer.is_some());
    let unread = [read("metadata"), read("url"), deleted]
        .into_iter()
        .filter(|answered| !answered)
        .count() as u64;
    let named = linked(&world);
    world.network(0, true)?;
    world.socket.close();
    Ok(Unlinked {
        unread,
        named: u64::from(named),
    })
}

/// A world where Alice filed a sealed file in a vault and lists its URL with a run whose row only a
/// dormant page keeps, once quiet.
fn filed(pack: &str, program: &str, dir: &Path) -> Result<World, String> {
    let mut world = World::open(program)?;
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let run = || Value::String("dormant".to_owned());
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", run()),
            (
                "pay",
                object(&[
                    ("owner", Value::String("alice".to_owned())),
                    ("salary", Value::Float64(1.0)),
                ]),
            ),
        ]),
    )?;
    let vault = created
        .get("vault")
        .cloned()
        .ok_or("vaults:create answered no vault")?;
    let upload = world.call(
        0,
        CallKind::Mutation,
        "vaults:generateUploadUrl",
        &object(&[]),
    )?;
    let upload = upload.as_str().ok_or("no upload URL")?.to_owned();
    let peer = world.peers.first_mut().ok_or("no device")?;
    let file = Value::String(peer.driven.uploaded(&upload, b"a file", "text/plain")?);
    world.call(
        0,
        CallKind::Mutation,
        "vaults:file",
        &object(&[
            ("vault", vault.clone()),
            ("n", Value::Float64(0.0)),
            ("file", file),
        ]),
    )?;
    let stale = world.socket.write(
        "reads:insert",
        &serde_json::json!({ "run": "dormant", "n": 1, "body": "x" }),
    )?;
    world.socket.write(
        "reads:insert",
        &serde_json::json!({ "run": "dormant", "n": 2, "body": "y" }),
    )?;
    let stale = stale
        .as_str()
        .ok_or("the insert returned no id")?
        .to_owned();
    let listing = (
        LIST,
        "vaults:files",
        object(&[("vault", vault), ("run", run())]),
    );
    let viewing = (VIEW, "reads:row", object(&[("id", Value::String(stale))]));
    watched(&mut world, vec![listing, viewing])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.driven
        .drive(vec![CoreInput::Unwatch { watch: VIEW }])?;
    world.settle()?;
    shifted(&mut world, 1, 50)?;
    Ok(world)
}

/// The gates of the list `name` answered `listed`, whose deployment's answer is the one row 2
/// bodied `body`: whether each passed.
fn gated(name: &str, listed: &Listed, body: &str) -> Vec<bool> {
    let whole = listed.last.as_deref() == Some(&[(2.0, body.to_owned())][..]);
    counted(
        name,
        &[
            (
                "answers listing a row only a dormant page holds",
                listed.stale,
            ),
            (
                "lists whose last answer is not the deployment's",
                u64::from(!whole),
            ),
        ],
    )
}

/// Each gate of the case `name`, a count that must be 0, printed: whether each passed.
fn counted(name: &str, gates: &[(&str, u64)]) -> Vec<bool> {
    gates
        .iter()
        .map(|&(gated, count)| {
            let pass = count == 0;
            println!(
                "{}",
                gate(
                    format!("core dormant {name}"),
                    gated,
                    "answers",
                    (1, 1),
                    (count, count),
                    "= 0",
                    pass
                )
            );
            pass
        })
        .collect()
}

/// As [`released`], the insert's answer lost: its receipt, which carries no row, settles it behind
/// the device's next write of the row, which the deployment refuses.
fn uncarried(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let run = object(&[("run", Value::String("dormant".to_owned()))]);
    watched(&mut world, vec![(LIST, "reads:under", run)])?;
    world.settle()?;
    wrote(&mut world, "reads:insert", &inserted(50.0, "x"))?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    world.socket.seat(peer.session);
    if !world.socket.severed(&mut peer.driven, Severs::Carried)? {
        return Err("the insert was never sent".to_owned());
    }
    world.network(0, false)?;
    let rows = world.socket.rows("reads")?;
    let id = rows
        .iter()
        .find(|row| row["n"] == 50.0)
        .and_then(|row| row["_id"].as_str())
        .ok_or("the deployment never ran the insert")?;
    world.socket.refuse("reads", id)?;
    wrote(&mut world, "reads:bump", &inserted(50.0, "mine"))?;
    world.network(0, true)?;
    let refused = world.socket.rejected()?.len();
    world.socket.refuse("reads", "")?;
    if refused != 1 {
        return Err(format!("{refused} writes refused"));
    }
    rewritten(world)
}

/// The gates of the rows this device inserts: whether each passed.
fn inserts(pack: &str, program: &str, dir: &Path) -> Result<Vec<bool>, String> {
    let mut passes = Vec::new();
    for (name, measure, unit) in [
        (
            "made",
            made as fn(&str, &str, &Path) -> Result<u64, String>,
            "inserts whose own turn left the list without a row the device inserted",
        ),
        (
            "refused",
            refused,
            "lists without a row this device inserted, its next write of the row refused",
        ),
        (
            "uncarried",
            uncarried,
            "lists showing such a row whose insert its receipt settled behind a refused write",
        ),
        (
            "released",
            released,
            "lists showing a row this device inserted as it stood before another client rewrote it",
        ),
    ] {
        let at = dir.join(name);
        let measured = measure(pack, program, &at);
        std::fs::remove_dir_all(&at).ok();
        let count = measured.map_err(|error| format!("{name}: {error}"))?;
        passes.extend(counted(name, &[(unit, count)]));
    }
    Ok(passes)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale dormant <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "dormant");
    let mut passes = Vec::new();
    for (name, list, roused) in [
        ("dormant", "reads:under", false),
        ("roused", "reads:under", true),
        ("paged", "reads:paged", false),
    ] {
        let at = dir.join(name);
        let measured = measured(pack, program, &at, list, roused);
        std::fs::remove_dir_all(&at).ok();
        let listed = match measured {
            Ok(listed) => listed,
            Err(error) => {
                eprintln!("dormant {name}: {error}");
                return ExitCode::FAILURE;
            }
        };
        println!(
            "dormant {}",
            serde_json::json!({ "row": name, "stale": listed.stale, "last": listed.last })
        );
        passes.extend(gated(name, &listed, "edited"));
    }
    let at = dir.join("opened");
    let measured = opened(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    let (listed, named) = match measured {
        Ok(opened) => opened,
        Err(error) => {
            eprintln!("dormant opened: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "dormant {}",
        serde_json::json!({ "row": "opened", "stale": listed.stale, "last": listed.last, "url": named })
    );
    passes.extend(gated("opened", &listed, "y"));
    let local = named
        .as_deref()
        .is_some_and(|url| url.contains("/__convex_embedded/file/"));
    passes.extend(counted(
        "opened",
        &[(
            "sealed URLs the answer names that are not the device's",
            u64::from(!local),
        )],
    ));
    let at = dir.join("unlinked");
    let measured = unlinked(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    let Unlinked { unread, named } = match measured {
        Ok(unlinked) => unlinked,
        Err(error) => {
            eprintln!("dormant unlinked: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "dormant {}",
        serde_json::json!({ "row": "unlinked", "unread": unread, "named": named })
    );
    passes.extend(counted(
        "unlinked",
        &[
            (
                "reads offline of the device's own upload that answered nothing",
                unread,
            ),
            ("lists naming the URL of a file the device deleted", named),
        ],
    ));
    match inserts(pack, program, &dir) {
        Ok(gates) => passes.extend(gates),
        Err(error) => {
            eprintln!("dormant {error}");
            return ExitCode::FAILURE;
        }
    }
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
