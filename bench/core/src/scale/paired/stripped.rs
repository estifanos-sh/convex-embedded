//! `core removed sealed`: optional sealed fields of a memo removed by Alice, a member of its vault
//! with Bob: a note, sealed of a plain string, and an aside, sealed of a collaborative text
//! (docs/spec/fields/sealed.yaml, Unindexed). Online, and out of the deployment's reach and back, she
//! removes one or both by a patch naming it `undefined`, or by a replace that leaves it out. Plain
//! Convex removes a field either way, so it is absent from her reads at once, and once she is online
//! from hers, Bob's, the deployment's row and hers past a reopening, and its removal is refused
//! nowhere. An aside in a vault that seals nothing, a collaborative text there, is the control. Then
//! Bob, away from the deployment, hears both removed over their link alone, and hears the
//! deployment refuse it; and the deployment's own mutation removes both. An outline, sealed of a rich
//! text, is removed as the aside is. `churned` holds the calls that write and remove one field.

use std::path::Path;

use binding::CallKind;
use value::Value;

use super::{World, churned, moved, object};

pub(super) const BOB: usize = 1;
const RUN: &str = "stripped";

/// What Alice removes, and how.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Removes {
    Note,
    Aside,
    Outline,
    Both,
    Replaced,
    Keyless,
}

impl Removes {
    const ALL: [Self; 6] = [
        Self::Note,
        Self::Aside,
        Self::Outline,
        Self::Both,
        Self::Replaced,
        Self::Keyless,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Note => "a sealed string patched away",
            Self::Aside => "a sealed collaborative text patched away",
            Self::Outline => "a sealed rich text patched away",
            Self::Both => {
                "a sealed string and a sealed collaborative text patched away by one call"
            }
            Self::Replaced => "both left out of a replace",
            Self::Keyless => {
                "a collaborative text patched away in a vault that seals nothing, its field sealed elsewhere"
            }
        }
    }

    /// The fields removed, and those that stand.
    const fn fields(self) -> (&'static [&'static str], &'static [&'static str]) {
        match self {
            Self::Note => (&["note"], &["memo", "aside", "outline"]),
            Self::Aside | Self::Keyless => (&["aside"], &["memo", "note", "outline"]),
            Self::Outline => (&["outline"], &["memo", "note", "aside"]),
            Self::Both | Self::Replaced => (&["note", "aside"], &["memo", "outline"]),
        }
    }
}

/// What went wrong with one removal.
struct Stripped {
    /// Its call refused, or its write kept as a rejected revision.
    refused: u64,
    /// Reads and deployment rows that hold a removed field.
    held: u64,
    /// Reads that lack a field that stands.
    lacked: u64,
}

pub(super) fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// Device `at`'s memo, by a query it never asked before.
pub(super) fn row(
    world: &mut World,
    at: usize,
    (vault, memo): (&str, &str),
) -> Result<Option<Value>, String> {
    let read = world.peer_mut(at)?.driven.next_call();
    let args = object(&[
        ("memo", text(memo)),
        ("vault", text(vault)),
        ("read", Value::Float64(f64::from(read))),
    ]);
    world.loaded(at, CallKind::Query, "vaults:opened", &args)
}

/// Alice's memo with its note and aside, each opened by every device of `readers`: the world, its
/// vault and its id.
pub(super) fn annotated(
    at: (&str, &str, &Path),
    keyless: bool,
) -> Result<(World, String, String, Vec<usize>), String> {
    let (pack, program, dir) = at;
    let (mut world, [mut vault, _], [mut memo, _]) = moved::apart((pack, program), dir)?;
    let mut readers = vec![0, BOB];
    if keyless {
        ([vault, _], memo) = moved::keyless(&mut world)?;
        readers.pop();
    }
    let args = object(&[
        ("memo", text(&memo)),
        ("vault", text(&vault)),
        ("note", text("noted")),
        ("aside", text("said")),
        (
            "outline",
            object(&[("text", text("drawn")), ("marks", Value::Array(Vec::new()))]),
        ),
    ]);
    world.call(0, CallKind::Mutation, "vaults:annotate", &args)?;
    world.settle()?;
    for at in &readers {
        if holding(&mut world, *at, (&vault, &memo))? != 2 {
            return Err(format!("device {at} opens no note and aside"));
        }
    }
    Ok((world, vault, memo, readers))
}

/// How many of the note and the aside device `at` opens to what Alice wrote.
fn holding(world: &mut World, at: usize, place: (&str, &str)) -> Result<u64, String> {
    let held = row(world, at, place)?;
    let held = |field: &str| held.as_ref().and_then(|row| row.get(field)).cloned();
    Ok(u64::from(held("note") == Some(text("noted")))
        + u64::from(held("aside") == Some(text("said"))))
}

/// What Alice asks to remove `gone` of `memo`.
pub(super) fn bare(memo: &str, gone: &[&str], whole: bool) -> Value {
    object(&[
        ("memo", text(memo)),
        ("note", Value::Boolean(gone.contains(&"note"))),
        ("aside", Value::Boolean(gone.contains(&"aside"))),
        ("outline", Value::Boolean(gone.contains(&"outline"))),
        ("whole", Value::Boolean(whole)),
        ("run", text(RUN)),
    ])
}

/// Alice and Bob out of the deployment's reach, she removes both, which he hears by their link: the
/// fields he still opens. She returns, the deployment refusing the removal, which he hears the same
/// way: the fields either does not open again, before he returns and after.
fn heard(at: (&str, &str, &Path)) -> Result<(u64, u64), String> {
    let (mut world, vault, memo, _) = annotated(at, false)?;
    let place = (vault.as_str(), memo.as_str());
    world.refuse(0, true)?;
    world.refuse(BOB, true)?;
    let args = bare(&memo, &["note", "aside"], false);
    world.call(0, CallKind::Mutation, "vaults:bare", &args)?;
    world.settle()?;
    let still = holding(&mut world, BOB, place)?;
    world
        .socket
        .write("notes:flag", &serde_json::json!({ "run": RUN }))?;
    world.refuse(0, false)?;
    world.settle()?;
    if moved::refusals(&mut world, 0, &memo)?.is_empty() {
        return Err("the deployment took a removal it was to refuse".to_owned());
    }
    let mut missing = 0;
    for when in ["bob away", "bob returned"] {
        if when == "bob returned" {
            world.refuse(BOB, false)?;
            world.settle()?;
        }
        for at in [0, BOB] {
            let held = holding(&mut world, at, place)?;
            println!("stripped heard, {when}: device {at} opens {held} of 2");
            missing += 2 - held;
        }
    }
    world.socket.close();
    Ok((still, missing))
}

/// The fields either device still opens once the deployment's own mutation removed both.
fn plucked(at: (&str, &str, &Path)) -> Result<u64, String> {
    let (mut world, vault, memo, readers) = annotated(at, false)?;
    let hosted = world.socket.rows("memos")?;
    let hosted = (hosted.iter())
        .find(|row| row["vault"] == vault.as_str() && row["n"] == 0.0)
        .ok_or("the deployment holds no memo")?;
    let args = serde_json::json!({ "memo": hosted["_id"] });
    if let Err(refused) = world.socket.write("vaults:pluck", &args) {
        println!("stripped, by the deployment's own mutation: {refused}");
    }
    world.settle()?;
    let mut still = 0;
    for at in readers {
        still += holding(&mut world, at, (&vault, &memo))?;
    }
    world.socket.close();
    Ok(still)
}

fn stripped(at: (&str, &str, &Path), removes: Removes, offline: bool) -> Result<Stripped, String> {
    let (mut world, vault, memo, readers) = annotated(at, removes == Removes::Keyless)?;
    let (gone, stands) = removes.fields();
    let mut found = Stripped {
        refused: 0,
        held: 0,
        lacked: 0,
    };
    if offline {
        world.refuse(0, true)?;
    }
    let args = bare(&memo, gone, removes == Removes::Replaced);
    if let Err(refused) = world.call(0, CallKind::Mutation, "vaults:bare", &args) {
        println!("stripped {}, offline {offline}: {refused}", removes.name());
        found.refused += 1;
    }
    for when in ["at once", "synced", "reopened"] {
        match when {
            "synced" => {
                if offline {
                    world.refuse(0, false)?;
                }
                world.settle()?;
            }
            "reopened" => world.restart_between(0, true, &|_| Ok(()))?,
            _ => {}
        }
        for at in readers.iter().filter(|at| **at == 0 || when == "synced") {
            let held = row(&mut world, *at, (&vault, &memo))?;
            let has = |field: &&str| held.as_ref().is_some_and(|row| row.get(field).is_some());
            let held: Vec<&str> = gone.iter().copied().filter(|field| has(field)).collect();
            let lacked = stands.iter().filter(|field| !has(field)).count() as u64;
            println!(
                "stripped {}, offline {offline}, {when}: device {at} still reads [{}], lacks {lacked}",
                removes.name(),
                held.join(",")
            );
            found.held += held.len() as u64;
            found.lacked += lacked;
        }
    }
    let rows = world.socket.rows("memos")?;
    let hosted = (rows.iter())
        .find(|row| row["vault"] == vault.as_str() && row["n"] == 0.0)
        .ok_or("the deployment holds no memo")?;
    found.held += gone
        .iter()
        .filter(|field| !hosted[**field].is_null())
        .count() as u64;
    found.refused += moved::refusals(&mut world, 0, &memo)?.len() as u64;
    world.socket.close();
    Ok(found)
}

/// Whether every gate passed.
pub(super) fn gates(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for removes in Removes::ALL {
        for offline in [false, true] {
            let at = dir.join("sealed");
            std::fs::remove_dir_all(&at).ok();
            let found = stripped((pack, program, &at), removes, offline);
            std::fs::remove_dir_all(&at).ok();
            let found = found.map_err(|error| format!("{}: {error}", removes.name()))?;
            let reach = if offline { "offline" } else { "online" };
            for (what, unit, count) in [
                ("removals refused", "removals", found.refused),
                ("reads and rows that hold it", "fields", found.held),
                ("reads that lack another field", "fields", found.lacked),
            ] {
                let gate = format!("{}, {reach}: {what}", removes.name());
                pass &= bench_trace::exact("core removed sealed", &gate, unit, count, 0);
            }
        }
    }
    let at = dir.join("sealed");
    let (still, missing) = heard((pack, program, &at.join("heard")))?;
    let plucked = plucked((pack, program, &at.join("plucked")))?;
    std::fs::remove_dir_all(&at).ok();
    for (gate, count) in [
        (
            "both patched away, heard by a co-member over their link alone: fields he still opens",
            still,
        ),
        (
            "and that removal refused: fields its writer or he does not open again, before he returns and after",
            missing,
        ),
        (
            "both patched away by the deployment's own mutation: fields a member still opens",
            plucked,
        ),
    ] {
        pass &= bench_trace::exact("core removed sealed", gate, "fields", count, 0);
    }
    pass &= churned::gates((pack, program, &at))?;
    Ok(pass)
}
