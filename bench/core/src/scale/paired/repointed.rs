//! `repointed <pack> <socket> [dir]`: a `v.id` field a plain `ctx.db.patch` moves to another row,
//! over the bench application's deployment in process as `paired.rs` plays it. Alice files a child
//! under the first of two parents she made, a dashboard or an internal mutation files it under the
//! second (`raw:reparent`), and her device and Bob's, who made none of them, each read the child and
//! both parents as rows online, then follow the child's field in a handler first asked offline, so
//! the device's own store answers it. Plain Convex reads the second parent everywhere
//! (docs/spec/fields/lineage.yaml, Inline). Then Alice edits a memo a plain write moved from one of
//! her vaults to the other (`raw:rehouse`), by her call or one nested in it, while Bob holds the
//! first vault alone (docs/spec/sync/peers.yaml, Projected).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::audiences::{joined as invited, opened, vaults};
use super::{Driven, Peer, World, object};

const RUN: &str = "repointed";
/// The parent the plain write files the child under.
const MOVED: f64 = 1.0;

/// The reads that followed the child's field, those that reached the parent the write moved it
/// from, and those that reached none.
#[derive(Default)]
struct Followed {
    reads: u64,
    left: Vec<String>,
    none: Vec<String>,
}

impl Followed {
    fn count(&mut self, at: usize, when: &str, reached: Option<&Value>, child: &Value) {
        self.reads += 1;
        let apart = match reached {
            Some(Value::Float64(n)) if *n == MOVED => return,
            Some(Value::Float64(_)) => &mut self.left,
            _ => &mut self.none,
        };
        apart.push(format!("device {at} {when} reads {child:?}"));
    }
}

fn named(n: f64) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(n)),
    ])
}

/// The hosted id of the one row of `table` that `held` accepts.
fn hosted(
    world: &mut World,
    table: &str,
    held: impl Fn(&serde_json::Value) -> bool,
) -> Result<String, String> {
    let rows = world.socket.rows(table)?;
    let mut found = rows.iter().filter(|row| row["run"] == RUN && held(row));
    match (
        found.next().and_then(|row| row["_id"].as_str()),
        found.next(),
    ) {
        (Some(id), None) => Ok(id.to_owned()),
        _ => Err(format!("the deployment holds no one such row of {table}")),
    }
}

/// The rows `name` answers device `at` for the run.
fn rows(world: &mut World, at: usize, name: &str) -> Result<Vec<Value>, String> {
    let run = object(&[("run", Value::String(RUN.to_owned()))]);
    match world.call(at, CallKind::Query, name, &run)? {
        Value::Array(rows) => Ok(rows),
        read => Err(format!("{name} answered {read:?}")),
    }
}

/// The `n` of the parent the child's field names among those device `at` reads, as its client
/// joins the two lists.
fn joined(world: &mut World, at: usize, when: &str, found: &mut Followed) -> Result<(), String> {
    let parents = rows(world, at, "settled:parents")?;
    let kin = rows(world, at, "settled:kin")?;
    let [child] = kin.as_slice() else {
        return Err(format!("device {at} {when} reads {} children", kin.len()));
    };
    let named = child.get("parent");
    let reached = parents
        .iter()
        .find(|parent| named.is_some() && parent.get("_id") == named)
        .and_then(|parent| parent.get("n"));
    found.count(at, when, reached, child);
    Ok(())
}

/// The `n` of the parent a handler's `ctx.db.get` of the child's field reaches on device `at`.
fn follow(world: &mut World, at: usize, when: &str, found: &mut Followed) -> Result<(), String> {
    let kin = rows(world, at, "settled:followed")?;
    let [child] = kin.as_slice() else {
        return Err(format!("device {at} {when} follows {} children", kin.len()));
    };
    found.count(at, when, child.get("n"), child);
    Ok(())
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Followed, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut first = None;
    for n in [0.0, MOVED] {
        let id = world.call(0, CallKind::Mutation, "settled:create", &named(n))?;
        first.get_or_insert(id);
        world.settle()?;
    }
    let first = first.ok_or("settled:create answered no id")?;
    let body = Value::String("x".to_owned());
    world.call(
        0,
        CallKind::Mutation,
        "settled:note",
        &object(&[("parent", first), ("body", body)]),
    )?;
    world.settle()?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let child = hosted(&mut world, "children", |_| true)?;
    let parent = hosted(&mut world, "parents", |row| {
        row["n"].as_f64() == Some(MOVED)
    })?;
    world.socket.write(
        "raw:reparent",
        &serde_json::json!({ "id": child, "parent": parent }),
    )?;
    world.settle()?;
    if hosted(&mut world, "children", |row| {
        row["parent"] == parent.as_str()
    })? != child
    {
        return Err("the deployment did not file the child under the second parent".to_owned());
    }
    let mut found = Followed::default();
    for at in [0, 1] {
        joined(&mut world, at, "online", &mut found)?;
    }
    for at in [0, 1] {
        world.network(at, false)?;
        joined(&mut world, at, "offline", &mut found)?;
        follow(&mut world, at, "offline", &mut found)?;
    }
    world.socket.close();
    Ok(found)
}

/// What Alice's edits of a memo a plain write moved between her two vaults came to, once her device
/// had read it in the vault it entered.
struct Rehoused {
    /// The documents her push of an edit read: of a memo no plain write moved, then of the moved
    /// one, three times over.
    unmoved: u64,
    read: Vec<u64>,
    /// Whether, after the first of the three, the deployment's row names the vault it entered and
    /// is placed there as a memo made in that vault is.
    paired: bool,
    placed: bool,
    /// The bytes her streams carried Bob, who joined only the vault the memo left: her edit of a
    /// memo still there, then her three of the moved one.
    stayed: u64,
    left: u64,
}

fn memo(world: &mut World, vault: &str, n: f64) -> Result<Value, String> {
    let args = object(&[
        ("vault", Value::String(vault.to_owned())),
        ("n", Value::Float64(n)),
        ("text", Value::String("memo".to_owned())),
    ]);
    let made = world.call(0, CallKind::Mutation, "vaults:memo", &args)?;
    world.settle()?;
    Ok(made)
}

/// Alice's edit of `memo`'s plain field, by a nested call or not: the bytes her streams carried Bob
/// for it and the documents its pushes read.
fn repad(world: &mut World, memo: &Value, pad: &str, nested: bool) -> Result<(u64, u64), String> {
    let sent = |world: &World| world.sent.get(&(0, 1)).copied().unwrap_or_default();
    let (before, pushed) = (sent(world), world.socket.pushes()?.len());
    let args = object(&[
        ("memo", memo.clone()),
        ("pad", Value::String(pad.to_owned())),
        ("nested", Value::Boolean(nested)),
    ]);
    world.call(0, CallKind::Mutation, "vaults:repad", &args)?;
    world.settle()?;
    let read = world.socket.pushes()?[pushed..]
        .iter()
        .filter_map(|push| push["read"].as_u64())
        .sum();
    Ok((sent(world) - before, read))
}

fn rehoused(pack: &str, program: &str, dir: &Path, nested: bool) -> Result<Rehoused, String> {
    let (mut world, pay) = opened(pack, program, dir)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.token = super::token("bob");
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let vaults = vaults(&mut world, &pay, (2, 1), RUN)?;
    let [left, entered] = vaults.as_slice() else {
        return Err("the deployment holds other than two vaults".to_owned());
    };
    invited(&mut world, 1, (left, 1))?;
    let moved = memo(&mut world, left, 0.0)?;
    let stayed = memo(&mut world, left, 1.0)?;
    memo(&mut world, entered, 2.0)?;
    let row = |world: &mut World, n: f64| -> Result<serde_json::Value, String> {
        world
            .socket
            .rows("memos")?
            .into_iter()
            .find(|row| row["n"].as_f64() == Some(n))
            .ok_or_else(|| "the deployment holds no such memo".to_owned())
    };
    let id = row(&mut world, 0.0)?["_id"].clone();
    let (stayed, unmoved) = repad(&mut world, &stayed, "padded", nested)?;
    world.socket.write(
        "raw:rehouse",
        &serde_json::json!({ "id": id, "vault": entered }),
    )?;
    world.settle()?;
    let listed = world.call(
        0,
        CallKind::Query,
        "vaults:memos",
        &object(&[("vault", Value::String(entered.clone()))]),
    )?;
    if !matches!(&listed, Value::Array(memos) if memos.len() == 2) {
        return Err(format!(
            "alice lists {listed:?} in the vault the memo entered"
        ));
    }
    let mut found = Rehoused {
        unmoved,
        read: Vec::new(),
        paired: false,
        placed: false,
        stayed,
        left: 0,
    };
    for pad in ["first", "again", "third"] {
        let (carried, read) = repad(&mut world, &moved, pad, nested)?;
        found.left += carried;
        found.read.push(read);
        if found.read.len() == 1 {
            let embedded = row(&mut world, 0.0)?["embedded"].clone();
            let beside = row(&mut world, 2.0)?["embedded"].clone();
            found.paired = embedded["pairs"][entered] == beside["pairs"][entered]
                && beside["pairs"][entered].is_string();
            found.placed = embedded["room"] == beside["room"] && !beside["room"].is_null();
        }
    }
    world.socket.close();
    Ok(found)
}

/// The last device taken out of the world, each link between it and another ended at both ends.
fn away(world: &mut World) -> Result<Peer, String> {
    let gone = world.peers.len() - 1;
    for ((at, link), (other, theirs)) in std::mem::take(&mut world.links) {
        if at != gone && other != gone {
            world.links.insert((at, link), (other, theirs));
            continue;
        }
        let ended = "closed".to_owned();
        world
            .peer_mut(at)?
            .inbox
            .push(binding::CoreInput::Unlinked { link, ended });
    }
    world.peers.pop().ok_or_else(|| "no such device".to_owned())
}

/// When Alice edits the memo a plain write moves, no page having shown her the move.
#[derive(Clone, Copy)]
enum Edits {
    /// Online, before the move.
    Before,
    /// Online, after it.
    Unread,
    /// Offline, before it, her push landing after.
    Offline,
}

const STAYED: &str = "bounded-stayed";
const LEFT: &str = "bounded-moved";

/// The messages that carried Bob, who joined only the vault the memo leaves and whose device comes
/// back last, Alice's edit of a memo still there and her edit of the moved one, made as `edits`
/// says, her device having read the moved memo in the vault it entered or (`lands` false) not.
fn bounded(
    (pack, program): (&str, &str),
    dir: &Path,
    edits: Edits,
    lands: bool,
) -> Result<[u64; 2], String> {
    let (mut world, pay) = opened(pack, program, dir)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.token = super::token("bob");
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let vaults = vaults(&mut world, &pay, (2, 1), RUN)?;
    let [left, entered] = vaults.as_slice() else {
        return Err("the deployment holds other than two vaults".to_owned());
    };
    invited(&mut world, 1, (left, 1))?;
    let moved = memo(&mut world, left, 0.0)?;
    let stayed = memo(&mut world, left, 1.0)?;
    let id = world
        .socket
        .rows("memos")?
        .into_iter()
        .find(|row| row["n"].as_f64() == Some(0.0))
        .ok_or("the deployment holds no memo to move")?["_id"]
        .clone();
    let mut bob = away(&mut world)?;
    world.texts = [(STAYED, 0), (LEFT, 0)].into();
    if matches!(edits, Edits::Offline) {
        world.network(0, false)?;
    }
    repad(&mut world, &stayed, STAYED, false)?;
    if !matches!(edits, Edits::Unread) {
        repad(&mut world, &moved, LEFT, false)?;
    }
    world.socket.write(
        "raw:rehouse",
        &serde_json::json!({ "id": id, "vault": entered }),
    )?;
    world.settle()?;
    match edits {
        Edits::Before => {}
        Edits::Unread => drop(repad(&mut world, &moved, LEFT, false)?),
        Edits::Offline => world.network(0, true)?,
    }
    if lands {
        let listed = world.call(
            0,
            CallKind::Query,
            "vaults:memos",
            &object(&[("vault", Value::String(entered.clone()))]),
        )?;
        if !matches!(&listed, Value::Array(memos) if memos.len() == 1) {
            return Err(format!(
                "alice lists {listed:?} in the vault the memo entered"
            ));
        }
    }
    bob.driven.drive(Vec::new())?;
    world.peers.push(bob);
    world.settle()?;
    let carried = |text| world.texts.get(text).copied().unwrap_or_default();
    let carried = [carried(STAYED), carried(LEFT)];
    world.socket.close();
    Ok(carried)
}

/// Whether each gate over what [`rehoused`] found of edits made `how` passes.
fn housed(how: &str, found: &Rehoused) -> [bool; 4] {
    println!(
        "rehoused {how}{}",
        serde_json::json!({ "unmoved": found.unmoved, "read": found.read,
            "paired": found.paired, "placed": found.placed,
            "stayed": found.stayed, "left": found.left })
    );
    let later = found.read.iter().skip(1).max().copied().unwrap_or(u64::MAX);
    [
        (
            "edit of a memo a plain write moved to another vault, of the two marks naming that vault its push leaves missing",
            "marks",
            u64::from(!found.paired) + u64::from(!found.placed),
            0,
        ),
        (
            "edits after the first of a memo a plain write moved, the documents a push reads over one of a memo none moved",
            "documents",
            later.saturating_sub(found.unmoved),
            0,
        ),
        (
            "edits of a memo a plain write moved, read in its new vault, carried to a member of its old vault alone",
            "bytes",
            found.left,
            0,
        ),
        (
            "edit of a memo no plain write moved that reached no member of its vault",
            "edits",
            u64::from(found.stayed == 0),
            0,
        ),
    ]
    .map(|(name, unit, count, bound)| {
        bench_trace::exact("", &format!("{how}{name}"), unit, count, bound)
    })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale repointed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(2)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("repointed-{}", std::process::id()));
    let measured = std::fs::create_dir_all(dir.parent().unwrap_or(&dir))
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir).and_then(|found| {
                let direct = rehoused(pack, program, &dir.join("direct"), false)?;
                let nested = rehoused(pack, program, &dir.join("nested"), true)?;
                let mut carried = Vec::new();
                for lands in [true, false] {
                    for edits in [Edits::Before, Edits::Unread, Edits::Offline] {
                        let at = dir.join(format!("bounded-{}", carried.len()));
                        carried.push(bounded((pack, program), &at, edits, lands)?);
                    }
                }
                Ok((found, [("", direct), ("nested ", nested)], carried))
            });
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let (found, rehoused, carried) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("repointed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "repointed {}",
        serde_json::json!({ "reads": found.reads, "left": found.left, "none": found.none })
    );
    let passes = [
        (
            "reads that followed a reference a plain write moved",
            found.reads,
            6,
        ),
        (
            "of those, reads that reached the row it named before",
            found.left.len() as u64,
            0,
        ),
        (
            "of those, reads that reached no row",
            found.none.len() as u64,
            0,
        ),
    ]
    .map(|(name, count, bound)| bench_trace::exact("", name, "reads", count, bound));
    let mut passes = passes.to_vec();
    for (how, found) in rehoused {
        passes.extend(housed(how, &found));
    }
    let (landed, unread) = carried.split_at(carried.len() / 2);
    let wrong = |runs: &[[u64; 2]], of: usize, want: u64| {
        runs.iter().filter(|carried| carried[of] != want).count() as u64
    };
    println!("bounded {}", serde_json::json!(carried));
    for (name, count) in [
        (
            "runs of an edit of a memo a plain write moves, made before it, after it unread or offline, that sent it to a member of the old vault who comes back once its author's device landed the move",
            wrong(landed, 1, 0),
        ),
        (
            "runs of an edit so made that sent that member other than one message while its author's device has not read the move (docs/spec/fields/lineage.yaml, Inline)",
            wrong(unread, 1, 1),
        ),
        (
            "runs of either that sent that member other than one message of the edit beside it, of a memo still in the old vault",
            wrong(&carried, 0, 1),
        ),
    ] {
        passes.push(bench_trace::exact("", name, "runs", count, 0));
    }
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
