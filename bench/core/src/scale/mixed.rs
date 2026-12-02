//! `mixed <pack> <socket> [seeds] [dir]`: seeded pushes mixing inserts, edits, deletes and writes
//! the deployment refuses, each settled by the real driver against the bench application's
//! deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). Online, the
//! device inserts a few rows of a run and settles them, held by a hosted watch over the run in
//! half the draws and released in the rest; offline, another client inserts, rewrites
//! and deletes rows of the same run while the device runs a drawn history over its own rows:
//! `reads:insert`, `reads:bump` and `reads:remove` by number, `reads:edit` by id (a hosted id, or
//! one minted earlier in the same push), and `reads:claim`, whose insert the deployment drops or
//! refuses where the other client took its number. A number both hold makes the deployment's
//! `.unique()` refuse the device's rewrite or delete of it, and a row the other client deleted its
//! edit. Where the watch holds the run, a row the other client inserted before the device went
//! offline is edited by id and then removed by a number the other client takes again, so the
//! deployment applies the edit and refuses the removal in one push. Online, its pushes carry the
//! whole history, each batch ending at a refused record.
//! Once after the seeds, a child the device files offline under a parent inserted in the same
//! mutation is rolled back to that write by a refusal (`lineage`).
//! Judged: the device's rows offline and its hosted watch's last answer equal the deployment's
//! rows by id, number and body; every refused record keeps its `rejected` revision
//! (docs/spec/sync/pages.yaml, Rejected; principles.NoLoss); and no answer the watch is handed
//! online shows a body the deployment no longer holds of a row the device inserted and deleted, or
//! the body the other client's row held before the device's applied edit (principles.Deterministic).

use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use storage::EmbeddedStore;
use value::{Object, Value};

use super::device::{Driven, now, request};
use super::heavy::Socket;

const REVISIONS: &str = "__e_revisions";
/// The numbers a history draws from: few, so the device and the other client meet on them.
const NUMBERS: u32 = 4;

/// A row as the deployment or the device names it.
type Row = (String, String, String);

/// xorshift64*: the history a seed draws.
struct Draw(u64);

impl Draw {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let drawn = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33;
        u32::try_from(drawn % u64::from(bound.max(1))).unwrap_or(0)
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn number(n: u32) -> Value {
    Value::Float64(f64::from(n))
}

/// The rows an answer of `reads:listed` holds, by id, number and body.
fn rows(answer: Option<&Value>) -> Result<BTreeSet<Row>, String> {
    let Some(Value::Array(items)) = answer else {
        return Err(format!("reads:listed answered {answer:?}"));
    };
    let mut rows = BTreeSet::new();
    for item in items {
        let Value::Object(row) = item else {
            return Err("a row that is not an object".to_owned());
        };
        match (row.get("_id"), row.get("n"), row.get("body")) {
            (Some(Value::String(id)), Some(Value::Float64(n)), Some(Value::String(body))) => {
                rows.insert((id.clone(), n.to_string(), body.clone()));
            }
            _ => return Err(format!("a row without its fields: {row:?}")),
        }
    }
    Ok(rows)
}

/// The rows the deployment holds of `run`, read over a connection of its own.
fn deployed(socket: &mut Socket, run: &str) -> Result<BTreeSet<Row>, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "reads:listed", "args": [{ "run": run }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let mut rows = BTreeSet::new();
    for row in transition["modifications"][0]["value"]
        .as_array()
        .ok_or_else(|| format!("reads:listed answered {transition}"))?
    {
        let (Some(id), Some(n), Some(body)) =
            (row["_id"].as_str(), row["n"].as_f64(), row["body"].as_str())
        else {
            return Err(format!("a deployed row without its fields: {row}"));
        };
        rows.insert((id.to_owned(), n.to_string(), body.to_owned()));
    }
    Ok(rows)
}

/// One seed's outcome: the history it drew, the deployment's rows, the device's offline and in
/// its hosted watch, the records the deployment refused and the revisions the store kept.
struct Mixed {
    history: Vec<String>,
    /// Each row its hosted watch was handed online with a body the deployment no longer holds: a
    /// row the device inserted and deleted shown again, or one shown as it stood before an
    /// applied write of the device.
    stale: BTreeSet<Row>,
    deployed: BTreeSet<Row>,
    local: BTreeSet<Row>,
    watched: BTreeSet<Row>,
    refused: usize,
    kept: u64,
}

impl Mixed {
    fn pass(&self) -> bool {
        self.local == self.deployed
            && self.watched == self.deployed
            && self.kept == self.refused as u64
            && self.stale.is_empty()
    }
}

/// The device's rows of the run as its history leaves them: each number's id.
struct Held(Vec<(u32, String, Vec<String>)>);

impl Held {
    fn id(&self, n: u32) -> Option<&str> {
        self.0
            .iter()
            .find(|(held, ..)| *held == n)
            .map(|(_, id, _)| id.as_str())
    }

    fn free(&self, draw: &mut Draw) -> Option<u32> {
        let free: Vec<u32> = (0..NUMBERS).filter(|n| self.id(*n).is_none()).collect();
        free.get(draw.below(u32::try_from(free.len()).unwrap_or(0)) as usize)
            .copied()
    }

    fn any(&mut self, draw: &mut Draw) -> Option<&mut (u32, String, Vec<String>)> {
        let at = draw.below(u32::try_from(self.0.len()).unwrap_or(0)) as usize;
        self.0.get_mut(at)
    }
}

fn inserted(answer: Option<Value>, name: &str) -> Result<String, String> {
    match answer {
        Some(Value::String(id)) => Ok(id),
        other => Err(format!("{name} answered {other:?}")),
    }
}

#[expect(clippy::too_many_lines, reason = "one history, a step after another")]
fn mixed(pack: &str, program: &str, dir: &Path, seed: u64) -> Result<Mixed, String> {
    let path = dir.join(format!("mixed-{seed}"));
    let run = format!("r:mixed:{seed}");
    let mut draw = Draw::new(seed);
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Mixed, String> {
        let mut history = Vec::new();
        socket.answer(&mut driven)?;
        let before = 1 + draw.below(3);
        for n in 0..before {
            driven
                .call(
                    CallKind::Mutation,
                    "reads:insert",
                    &object(&[("run", text(&run)), ("n", number(n)), ("body", text("pre"))]),
                )?
                .ok_or("reads:insert did not settle")?;
        }
        socket.answer(&mut driven)?;
        let all = object(&[("run", text(&run))]);
        let watch = CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "reads:listed", &all),
            hosted: true,
        };
        // A watch over the run keeps its settled rows held; without one they leave the device.
        let watching = draw.below(2) == 0;
        // A row the other client inserted, which the watch holds on the device: offline the device
        // edits it by id and removes it by a number the other client takes again, so one push
        // has the deployment apply the edit and refuse the removal, and the row goes back to the
        // edit (docs/spec/sync/pages.yaml, Rejected).
        if watching {
            socket.write(
                "reads:insert",
                &serde_json::json!({ "run": run, "n": NUMBERS, "body": "theirs" }),
            )?;
            driven.drive(vec![watch.clone()])?;
            socket.answer(&mut driven)?;
        }
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let listed = rows(driven.call(CallKind::Query, "reads:listed", &all)?.as_ref())?;
        let theirs = listed
            .iter()
            .find(|(_, n, _)| n.parse::<u32>() == Ok(NUMBERS))
            .map(|(id, ..)| id.clone());
        let mut held = Held(
            listed
                .into_iter()
                .filter_map(|(id, n, _)| Some((n.parse().ok()?, id, Vec::new())))
                .filter(|(n, ..)| *n < NUMBERS)
                .collect(),
        );
        history.push(format!(
            "pre {before}{}",
            if watching { " watched" } else { "" }
        ));
        // The deployment's count of rows by number, as the other client finds them.
        let mut there: Vec<u32> = (0..NUMBERS).map(|n| u32::from(n < before)).collect();
        for step in 0..=draw.below(4) {
            let n = draw.below(NUMBERS);
            let count = there.get(n as usize).copied().unwrap_or(0);
            let args = serde_json::json!({ "run": run, "n": n, "body": format!("o{step}") });
            match draw.below(3) {
                1 if count == 1 => {
                    socket.write("reads:bump", &args)?;
                    history.push(format!("other bump {n}"));
                }
                2 if count == 1 => {
                    socket.write("reads:remove", &serde_json::json!({ "run": run, "n": n }))?;
                    there[n as usize] = 0;
                    history.push(format!("other remove {n}"));
                }
                _ => {
                    socket.write(
                        "reads:insert",
                        &serde_json::json!({ "run": run, "n": n, "body": "x" }),
                    )?;
                    there[n as usize] = count + 1;
                    history.push(format!("other insert {n}"));
                }
            }
        }
        // The bodies of the rows the device inserted with `reads:insert` and deleted, each written
        // once: the deployment applies each write to such a row to the same row or refuses it,
        // where a claimed row's number may name the other client's row there.
        let mut gone = Vec::new();
        let mut inserts = Vec::new();
        for step in 0..4 + draw.below(9) {
            let body = format!("d{step}");
            match draw.below(6) {
                0 | 1 => {
                    let Some(n) = held.free(&mut draw) else {
                        continue;
                    };
                    let id = inserted(
                        driven.call(
                            CallKind::Mutation,
                            "reads:insert",
                            &object(&[
                                ("run", text(&run)),
                                ("n", number(n)),
                                ("body", text(&body)),
                            ]),
                        )?,
                        "reads:insert",
                    )?;
                    inserts.push(body.clone());
                    held.0.push((n, id, vec![body]));
                    history.push(format!("insert {n}"));
                }
                2 => {
                    let Some((n, _, bodies)) = held.any(&mut draw) else {
                        continue;
                    };
                    let n = *n;
                    bodies.push(body.clone());
                    driven.call(
                        CallKind::Mutation,
                        "reads:bump",
                        &object(&[("run", text(&run)), ("n", number(n)), ("body", text(&body))]),
                    )?;
                    history.push(format!("bump {n}"));
                }
                3 => {
                    let Some((n, id, bodies)) = held.any(&mut draw) else {
                        continue;
                    };
                    let (n, id) = (*n, id.clone());
                    bodies.push(body.clone());
                    driven.call(
                        CallKind::Mutation,
                        "reads:edit",
                        &object(&[("id", text(&id)), ("body", text(&body))]),
                    )?;
                    history.push(format!("edit {n}"));
                }
                4 => {
                    let Some((n, _, bodies)) = held.any(&mut draw) else {
                        continue;
                    };
                    let n = *n;
                    if !bodies.is_empty() && inserts.contains(&bodies[0]) {
                        gone.append(bodies);
                    }
                    driven.call(
                        CallKind::Mutation,
                        "reads:remove",
                        &object(&[("run", text(&run)), ("n", number(n))]),
                    )?;
                    held.0.retain(|(held, ..)| *held != n);
                    history.push(format!("remove {n}"));
                }
                _ => {
                    let Some(n) = held.free(&mut draw) else {
                        continue;
                    };
                    let refuse = draw.below(2) == 0;
                    let id = inserted(
                        driven.call(
                            CallKind::Mutation,
                            "reads:claim",
                            &object(&[
                                ("run", text(&run)),
                                ("n", number(n)),
                                ("body", text(&body)),
                                ("refuse", Value::Boolean(refuse)),
                            ]),
                        )?,
                        "reads:claim",
                    )?;
                    held.0.push((n, id, vec![body]));
                    history.push(format!("claim {n}{}", if refuse { " refuse" } else { "" }));
                }
            }
        }
        if let Some(id) = &theirs {
            socket.write(
                "reads:insert",
                &serde_json::json!({ "run": run, "n": NUMBERS, "body": "x" }),
            )?;
            driven.call(
                CallKind::Mutation,
                "reads:edit",
                &object(&[("id", text(id)), ("body", text("edited"))]),
            )?;
            driven.call(
                CallKind::Mutation,
                "reads:remove",
                &object(&[("run", text(&run)), ("n", number(NUMBERS))]),
            )?;
            history.push(format!(
                "other insert {NUMBERS}, edit theirs, remove {NUMBERS}"
            ));
        }
        socket.heard = Some(Vec::new());
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        if !watching {
            driven.drive(vec![watch])?;
            socket.answer(&mut driven)?;
        }
        let mut watched = BTreeSet::new();
        let mut handed = BTreeSet::new();
        for publication in driven.published.take().into_iter().flatten() {
            if let (true, Some(CoreAnswer::Returned { value })) =
                (publication.subscribers.contains(&1), publication.answer)
            {
                let value =
                    Value::decode(&value).map_err(|_| "an undecodable answer".to_owned())?;
                watched = rows(Some(&value))?;
                handed.extend(watched.iter().cloned());
            }
        }
        let refused = socket
            .heard
            .take()
            .into_iter()
            .flatten()
            .map(|frame| frame.matches(r#""outcome":"rejected""#).count())
            .sum();
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let local = rows(driven.call(CallKind::Query, "reads:listed", &all)?.as_ref())?;
        let deployed = deployed(&mut socket, &run)?;
        let stale = handed
            .into_iter()
            .filter(|(_, _, body)| {
                (gone.contains(body) || (theirs.is_some() && body == "theirs"))
                    && !deployed.iter().any(|(_, _, held)| held == body)
            })
            .collect();
        Ok(Mixed {
            history,
            stale,
            deployed,
            local,
            watched,
            refused,
            kept: 0,
        })
    })();
    socket.close();
    drop(driven);
    let mut mixed = ran?;
    mixed.kept = kept(pack, &path)?;
    Ok(mixed)
}

/// A child as an answer of `settled:kin` names it: its id, its parent's and its body.
type Kin = BTreeSet<(String, String, String)>;

fn kin(answer: Option<&Value>) -> Result<Kin, String> {
    let Some(Value::Array(items)) = answer else {
        return Err(format!("settled:kin answered {answer:?}"));
    };
    items
        .iter()
        .map(
            |item| match (item.get("_id"), item.get("parent"), item.get("body")) {
                (
                    Some(Value::String(id)),
                    Some(Value::String(parent)),
                    Some(Value::String(body)),
                ) => Ok((id.clone(), parent.clone(), body.clone())),
                _ => Err(format!("a child without its fields: {item:?}")),
            },
        )
        .collect()
}

/// The children the deployment holds of `run`, read over a connection of its own.
fn deployed_kin(socket: &mut Socket, run: &str) -> Result<Kin, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "settled:kin", "args": [{ "run": run }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    transition["modifications"][0]["value"]
        .as_array()
        .ok_or_else(|| format!("settled:kin answered {transition}"))?
        .iter()
        .map(|row| {
            match (
                row["_id"].as_str(),
                row["parent"].as_str(),
                row["body"].as_str(),
            ) {
                (Some(id), Some(parent), Some(body)) => {
                    Ok((id.to_owned(), parent.to_owned(), body.to_owned()))
                }
                _ => Err(format!("a deployed child without its fields: {row}")),
            }
        })
        .collect::<Result<Kin, String>>()
}

/// A child the deployment holds, held by a hosted watch; offline the device files it under a
/// parent it inserts in the same mutation, which the deployment applies and whose answer leaves
/// the child out, so the child's kept accepted base is the device's write, naming the parent by
/// the id the device minted; then the device rewrites the child's body, which the deployment
/// refuses, rolling the child back to that base (docs/spec/sync/pages.yaml, Rejected). Judged: the
/// device's child offline and its watch's last answer equal the deployment's, the parent named by
/// its hosted id (docs/spec/storage/ids.md, Queued).
fn lineage(pack: &str, program: &str, dir: &Path) -> Result<(Kin, Kin, Kin), String> {
    let path = dir.join("lineage");
    let run = "r:mixed:lineage";
    let all = object(&[("run", text(run))]);
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<(Kin, Kin, Kin), String> {
        socket.answer(&mut driven)?;
        let watch = |watch, name| CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, name, &all),
            hosted: true,
        };
        driven.drive(vec![watch(1, "settled:kin"), watch(2, "settled:parents")])?;
        socket.answer(&mut driven)?;
        let parent = inserted(
            driven.call(
                CallKind::Mutation,
                "settled:create",
                &object(&[("run", text(run)), ("n", number(0))]),
            )?,
            "settled:create",
        )?;
        socket.answer(&mut driven)?;
        driven.call(
            CallKind::Mutation,
            "settled:note",
            &object(&[("parent", text(&parent)), ("body", text("c"))]),
        )?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let held = kin(driven.call(CallKind::Query, "settled:kin", &all)?.as_ref())?;
        let (child, ..) = held.first().ok_or("the device holds no child")?.clone();
        socket.write(
            "reads:insert",
            &serde_json::json!({ "run": run, "n": 0, "body": "theirs" }),
        )?;
        driven.call(
            CallKind::Mutation,
            "settled:adopt",
            &object(&[("child", text(&child)), ("n", number(1))]),
        )?;
        driven.call(
            CallKind::Mutation,
            "settled:mark",
            &object(&[
                ("child", text(&child)),
                ("body", text("mine")),
                ("run", text(run)),
                ("n", number(0)),
            ]),
        )?;
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let mut watched = Kin::new();
        for publication in driven.published.take().into_iter().flatten() {
            if let (true, Some(CoreAnswer::Returned { value })) =
                (publication.subscribers.contains(&1), publication.answer)
            {
                let value =
                    Value::decode(&value).map_err(|_| "an undecodable answer".to_owned())?;
                watched = kin(Some(&value))?;
            }
        }
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let local = kin(driven.call(CallKind::Query, "settled:kin", &all)?.as_ref())?;
        let deployed = deployed_kin(&mut socket, run)?;
        Ok((deployed, local, watched))
    })();
    socket.close();
    ran
}

/// The revisions the store at `path` holds.
fn kept(pack: &str, path: &Path) -> Result<u64, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let db = path.join("device.db").to_string_lossy().into_owned();
    let store = EmbeddedStore::open(
        &db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(failed)?;
    let schema = super::device::schema(&super::device::place(pack, &path.join("laid"))?)?;
    store.migration().prepare(&schema).map_err(failed)?;
    Ok(u64::try_from(store.doc().count().read(REVISIONS).map_err(failed)?).unwrap_or(0))
}

fn listed(rows: &BTreeSet<Row>) -> serde_json::Value {
    rows.iter()
        .map(|(id, n, body)| serde_json::json!([id, n, body]))
        .collect()
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale mixed <pack> <socket.mjs> [seeds] [dir]");
        return ExitCode::FAILURE;
    };
    let seeds = args
        .get(2)
        .and_then(|seeds| seeds.parse::<u64>().ok())
        .unwrap_or(50);
    let dir = args.get(3).map_or_else(
        || std::env::temp_dir().join("device-harness/mixed"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    let (mut refused, mut kept) = (0, 0);
    for seed in 1..=seeds {
        match mixed(pack, program, &dir, seed) {
            Ok(mixed) => {
                refused += mixed.refused;
                kept += mixed.kept;
                if !mixed.pass() {
                    eprintln!(
                        "red {}",
                        serde_json::json!({
                            "seed": seed,
                            "history": mixed.history,
                            "deployed": listed(&mixed.deployed),
                            "local": listed(&mixed.local),
                            "watched": listed(&mixed.watched),
                            "stale": listed(&mixed.stale),
                            "refused": mixed.refused,
                            "kept": mixed.kept,
                        })
                    );
                    red.push(seed);
                }
            }
            Err(error) => {
                eprintln!("mixed {seed}: {error}");
                red.push(seed);
            }
        }
    }
    match lineage(pack, program, &dir) {
        Ok((deployed, local, watched)) if local == deployed && watched == deployed => {}
        Ok((deployed, local, watched)) => {
            let listed = |rows: &Kin| -> serde_json::Value {
                rows.iter()
                    .map(|(id, parent, body)| serde_json::json!([id, parent, body]))
                    .collect()
            };
            eprintln!(
                "red {}",
                serde_json::json!({
                    "lineage": true,
                    "deployed": listed(&deployed),
                    "local": listed(&local),
                    "watched": listed(&watched),
                })
            );
            red.push(0);
        }
        Err(error) => {
            eprintln!("mixed lineage: {error}");
            red.push(0);
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": format!("{seeds} seeded pushes mixing inserts, edits, deletes and refused writes settle to the deployment's rows, each refusal kept"),
            "refused": refused,
            "kept": kept,
            "red": red,
            "pass": red.is_empty(),
        })
    );
    if red.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
