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

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::{Driven, Peer, World, object, request, token};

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
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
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
    let (world, _) = filed(pack, program, dir, true)?;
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

/// As [`opened`], over a file a plain row names; Alice deletes the file offline: whether the list's
/// answer then still names its URL, which her own delete ends (docs/spec/queries/watches.yaml,
/// `OwnWrites`; docs/spec/files/storage.yaml, Delete).
fn unlinked(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let (mut world, file) = filed(pack, program, dir, false)?;
    world.network(0, false)?;
    world.loaded(
        0,
        CallKind::Mutation,
        "vaults:unlink",
        &object(&[("id", file)]),
    )?;
    let named = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&LIST))
        .filter_map(|publication| publication.answer.as_ref())
        .next_back()
        .and_then(url);
    world.network(0, true)?;
    world.socket.close();
    Ok(u64::from(named.is_some()))
}

/// A world where Alice uploaded a file, filed `sealed` in a vault, and lists its URL with a run
/// whose row only a dormant page keeps, once quiet: the world and the file.
fn filed(pack: &str, program: &str, dir: &Path, sealed: bool) -> Result<(World, Value), String> {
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
    let (named, owner) = if sealed {
        ("vaults:file", ("vault", vault.clone()))
    } else {
        ("vaults:attach", ("run", run()))
    };
    world.call(
        0,
        CallKind::Mutation,
        named,
        &object(&[owner, ("n", Value::Float64(0.0)), ("file", file.clone())]),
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
    let listing = if sealed {
        (
            LIST,
            "vaults:files",
            object(&[("vault", vault), ("run", run())]),
        )
    } else {
        (
            LIST,
            "vaults:linked",
            object(&[("id", file.clone()), ("run", run())]),
        )
    };
    let viewing = (VIEW, "reads:row", object(&[("id", Value::String(stale))]));
    watched(&mut world, vec![listing, viewing])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.driven
        .drive(vec![CoreInput::Unwatch { watch: VIEW }])?;
    world.settle()?;
    shifted(&mut world, 1, 50)?;
    Ok((world, file))
}

/// The gates of the list `name` answered `listed`, whose deployment's answer is the one row 2
/// bodied `body`: whether each passed.
fn gated(name: &str, listed: &Listed, body: &str) -> Vec<bool> {
    let whole = listed.last.as_deref() == Some(&[(2.0, body.to_owned())][..]);
    [
        (
            "answers listing a row only a dormant page holds",
            listed.stale,
        ),
        (
            "lists whose last answer is not the deployment's",
            u64::from(!whole),
        ),
    ]
    .into_iter()
    .map(|(gated, count)| {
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

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale dormant <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("dormant"),
        PathBuf::from,
    );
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
    let at = dir.join("unlinked");
    let measured = unlinked(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    let named = match measured {
        Ok(named) => named,
        Err(error) => {
            eprintln!("dormant unlinked: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "dormant {}",
        serde_json::json!({ "row": "unlinked", "named": named })
    );
    let pass = named == 0;
    println!(
        "{}",
        gate(
            "core dormant unlinked",
            "lists naming the URL of a file the device deleted",
            "answers",
            (1, 1),
            (named, named),
            "= 0",
            pass
        )
    );
    passes.push(pass);
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
