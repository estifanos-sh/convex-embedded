//! `core removed sealed`: a memo's aside, sealed of a collaborative text, written and removed by one
//! call, which leaves what plain Convex's writes in turn leave: a removal is of the value it finds,
//! an envelope or a text (docs/spec/fields/sealed.yaml, Unindexed). And Alice's new aside against
//! Bob's removal of the old one, neither having heard the other: over their link alone both read
//! one of the two, whichever called first, and once each is back the one the deployment took last.

use std::path::Path;

use binding::CallKind;
use value::Value;

use super::ordered::{pay, watch};
use super::stripped::{BOB, annotated, bare, row, text};
use super::{World, moved, object};

const NEW: &str = "said again";

/// One call that writes and removes an aside.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Churn {
    WriteRemove,
    RemoveWrite,
    InsertRemove,
    KeylessInsertRemove,
    KeylessWriteRemove,
}

impl Churn {
    const ALL: [Self; 5] = [
        Self::WriteRemove,
        Self::RemoveWrite,
        Self::InsertRemove,
        Self::KeylessInsertRemove,
        Self::KeylessWriteRemove,
    ];

    /// Its gate's name, and what the call does in turn.
    const fn name(self) -> (&'static str, &'static str) {
        match self {
            Self::WriteRemove => (
                "a new sealed text written and removed in one call",
                "write, remove",
            ),
            Self::RemoveWrite => (
                "a sealed text removed and a new one written in one call",
                "remove, write",
            ),
            Self::InsertRemove => (
                "a memo inserted with a sealed text its call removes",
                "insert, remove",
            ),
            Self::KeylessInsertRemove => (
                "a memo inserted with a text its call removes, in a vault that seals nothing",
                "insert, remove",
            ),
            Self::KeylessWriteRemove => (
                "a new text written and removed in one call, in a vault that seals nothing",
                "write, remove",
            ),
        }
    }
}

/// `device`'s aside of the memo, as its gate prints it.
fn aside(world: &mut World, at: usize, place: (&str, &str)) -> Result<String, String> {
    Ok(match row(world, at, place)? {
        Some(Value::Object(row)) => match row.get("aside") {
            None => "none".to_owned(),
            Some(Value::String(aside)) => aside.clone(),
            Some(_) => "unopened".to_owned(),
        },
        Some(Value::String(place)) => place,
        other => format!("{other:?}"),
    })
}

/// The reads and deployment rows other than what plain Convex leaves, and the refusals.
fn churned(at: (&str, &str, &Path), churn: Churn, offline: bool) -> Result<u64, String> {
    let keyless = matches!(
        churn,
        Churn::KeylessInsertRemove | Churn::KeylessWriteRemove
    );
    let (mut world, vault, mut memo, readers) = annotated(at, keyless)?;
    let (name, how) = churn.name();
    let wanted = if churn == Churn::RemoveWrite {
        NEW
    } else {
        "none"
    };
    if offline {
        world.refuse(0, true)?;
    }
    let args = object(&[
        ("memo", text(&memo)),
        ("vault", text(&vault)),
        ("text", text("churned")),
        ("aside", text(NEW)),
        ("how", text(how)),
    ]);
    let mut wrong = 0;
    match world.call(0, CallKind::Mutation, "vaults:churn", &args) {
        Ok(Value::String(made)) => memo = made,
        answered => {
            let said = answered
                .err()
                .unwrap_or_else(|| "answered no id".to_owned());
            println!("churned {name}, offline {offline}: {said}");
            wrong += 1;
        }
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
            let shown = aside(&mut world, *at, (&vault, &memo))?;
            println!("churned {name}, offline {offline}, {when}: device {at} reads {shown}");
            wrong += u64::from(shown != wanted);
        }
    }
    let rows = world.socket.rows("memos")?;
    let n = if how == "insert, remove" { 9.0 } else { 0.0 };
    let hosted = (rows.iter()).find(|row| row["vault"] == vault.as_str() && row["n"] == n);
    if hosted.is_none() {
        println!("churned {name}, offline {offline}: the deployment holds no such memo");
    }
    wrong += u64::from(hosted.is_none_or(|row| row["aside"].is_null() != (wanted == "none")));
    let refused = moved::refusals(&mut world, 0, &memo)?;
    if !refused.is_empty() {
        let codes = refused.join(", ");
        println!("churned {name}, offline {offline}: refused {codes}");
    }
    world.socket.close();
    Ok(wrong + refused.len() as u64)
}

/// Alice moves her memo into a vault that seals nothing, by a call that writes its text again and
/// removes every other sealed one: the ways it ends other than refused `EMBEDDED_INVALID_ARGUMENT`
/// to its caller with nothing written (docs/spec/fields/sealed.yaml, Image).
fn crossed(at: (&str, &str, &Path), offline: bool) -> Result<u64, String> {
    let (mut world, vault, memo, _) = annotated(at, false)?;
    let ([into, _], _) = moved::keyless(&mut world)?;
    if offline {
        world.refuse(0, true)?;
    }
    let args = object(&[
        ("memo", text(&memo)),
        ("vault", text(&into)),
        ("text", text("crossed")),
        ("aside", text(NEW)),
        ("how", text("move, remove")),
    ]);
    let heard = (world.call(0, CallKind::Mutation, "vaults:churn", &args))
        .map_or_else(|refused| refused, |_| "taken".to_owned());
    println!("crossed, offline {offline}: her call is answered {heard}");
    let mut wrong = u64::from(!heard.contains("EMBEDDED_INVALID_ARGUMENT"));
    if offline {
        world.refuse(0, false)?;
    }
    world.settle()?;
    let shown = aside(&mut world, 0, (&vault, &memo))?;
    println!("crossed, offline {offline}: she reads {shown} where it was");
    wrong += u64::from(shown != "said");
    let refused = moved::refusals(&mut world, 0, &memo)?.join(", ");
    let words = world.peer(0)?.rejections.join("; ");
    println!("crossed, offline {offline}: her device keeps {refused}, told {words}");
    wrong += u64::from(!refused.is_empty());
    for refusal in world.socket.rejected()? {
        println!("crossed, offline {offline}: the deployment refused {refusal}");
    }
    let rows = world.socket.rows("memos")?;
    let stays = (rows.iter())
        .any(|row| row["vault"] == vault.as_str() && row["n"] == 0.0 && !row["aside"].is_null());
    world.socket.close();
    Ok(wrong + u64::from(!stays))
}

/// Alice moves a secret, whose one sealed value is no collaborative text, between a vault that seals
/// and one that seals nothing, `sealing` the way she moves it, by a call that writes that value
/// again: the ways it ends other than refused `EMBEDDED_INVALID_ARGUMENT` to its caller with
/// nothing written (docs/spec/fields/sealed.yaml, Image).
fn repaid(at: (&str, &str, &Path), sealing: bool, offline: bool) -> Result<u64, String> {
    const PAID: u32 = 41;
    let (pack, program, dir) = at;
    let (mut world, [sealed, _], _) = moved::apart((pack, program), dir)?;
    let ([open, _], _) = moved::keyless(&mut world)?;
    let (from, into) = if sealing {
        (open, sealed)
    } else {
        (sealed, open)
    };
    let before = world.socket.rows("secrets")?;
    let stocked = object(&[
        ("vault", text(&from)),
        ("count", Value::Float64(1.0)),
        ("pay", pay("alice", 1.0)),
    ]);
    world.call(0, CallKind::Mutation, "vaults:stock", &stocked)?;
    world.settle()?;
    let secret = (world.socket.rows("secrets")?.into_iter())
        .find(|row| before.iter().all(|held| held["_id"] != row["_id"]))
        .ok_or("the deployment holds no secret")?;
    let id = secret["_id"].as_str().ok_or("a secret has no id")?;
    let named = object(&[("secret", text(id))]);
    watch(&mut world, 0, PAID, "vaults:secret", &named)?;
    if offline {
        world.refuse(0, true)?;
    }
    let args = object(&[
        ("secret", text(id)),
        ("vault", text(&into)),
        ("pay", pay("alice", 2.0)),
    ]);
    let heard = (world.call(0, CallKind::Mutation, "vaults:movePaid", &args))
        .map_or_else(|refused| refused, |_| "taken".to_owned());
    println!("repaid, sealing {sealing}, offline {offline}: her call is answered {heard}");
    let mut wrong = u64::from(!heard.contains("EMBEDDED_INVALID_ARGUMENT"));
    if offline {
        world.refuse(0, false)?;
    }
    world.settle()?;
    let shown = world.loaded(0, CallKind::Query, "vaults:secret", &named)?;
    let stood = shown.as_ref().and_then(|row| row.get("pay")) == Some(&pay("alice", 1.0));
    println!("repaid, sealing {sealing}, offline {offline}: she reads the pay as it was {stood}");
    wrong += u64::from(!stood);
    let kept = world.loaded(0, CallKind::Query, "vaults:refusedPays", &object(&[]))?;
    let kept = kept
        .as_ref()
        .and_then(Value::as_array)
        .map_or(0, <[Value]>::len);
    println!("repaid, sealing {sealing}, offline {offline}: her device keeps {kept} refused");
    wrong += u64::from(kept != 0);
    for refusal in world.socket.rejected()? {
        println!("repaid, sealing {sealing}, offline {offline}: the deployment refused {refusal}");
    }
    let rows = world.socket.rows("secrets")?;
    let held = rows.iter().find(|row| row["_id"] == secret["_id"]);
    let stays =
        held.is_some_and(|row| row["vault"] == secret["vault"] && row["pay"] == secret["pay"]);
    println!("repaid, sealing {sealing}, offline {offline}: the deployment's row stays {stays}");
    world.socket.close();
    Ok(wrong + u64::from(!stays))
}

/// What the two read once both calls crossed their link alone, `first` calling first, and how many
/// reads and deployment rows are other than the last the deployment took, `back` returning first.
fn raced(at: (&str, &str, &Path), first: usize, back: usize) -> Result<([String; 2], u64), String> {
    let (mut world, vault, memo, _) = annotated(at, false)?;
    let place = (vault.as_str(), memo.as_str());
    world.refuse(0, true)?;
    world.refuse(BOB, true)?;
    let write = object(&[
        ("memo", text(&memo)),
        ("vault", text(&vault)),
        ("text", text("raced")),
        ("aside", text(NEW)),
        ("how", text("remove, write")),
    ]);
    let args = bare(&memo, &["aside"], false);
    let calls = [("vaults:churn", &write), ("vaults:bare", &args)];
    for at in [first, 1 - first] {
        let (name, args) = calls[at];
        moved::ran(world.peer_mut(at)?, name, args)?;
    }
    world.settle()?;
    let linked = [aside(&mut world, 0, place)?, aside(&mut world, BOB, place)?];
    for at in [back, 1 - back] {
        world.refuse(at, false)?;
        world.settle()?;
    }
    let wanted = if back == 0 { "none" } else { NEW };
    let mut wrong = 0;
    for at in [0, BOB] {
        let shown = aside(&mut world, at, place)?;
        println!("raced, {first} first, {back} back first: device {at} reads {shown}");
        wrong += u64::from(shown != wanted);
    }
    let rows = world.socket.rows("memos")?;
    let hosted = (rows.iter())
        .find(|row| row["vault"] == vault.as_str() && row["n"] == 0.0)
        .ok_or("the deployment holds no memo")?;
    wrong += u64::from(hosted["aside"].is_null() != (wanted == "none"));
    world.socket.close();
    let [alice, bob] = &linked;
    println!("raced, {first} first: over the link {alice}, {bob}");
    Ok((linked, wrong))
}

/// Whether every gate of a secret moved between a vault that seals and one that does not passed.
fn paid((pack, program, dir): (&str, &str, &Path)) -> Result<bool, String> {
    let mut pass = true;
    for (sealing, way) in [
        (false, "into a vault that seals nothing"),
        (true, "from a vault that seals nothing into one that seals"),
    ] {
        for (offline, reach) in [(false, "online"), (true, "offline")] {
            std::fs::remove_dir_all(dir).ok();
            let wrong = repaid((pack, program, dir), sealing, offline)?;
            pass &= bench_trace::exact(
                "core removed sealed",
                &format!(
                    "a row with no sealed text moved {way} by a call that rewrites its sealed value, {reach}: ends other than EMBEDDED_INVALID_ARGUMENT to its caller, nothing written"
                ),
                "ends",
                wrong,
                0,
            );
        }
    }
    Ok(pass)
}

/// Whether every gate passed.
pub(super) fn gates((pack, program, dir): (&str, &str, &Path)) -> Result<bool, String> {
    let mut pass = true;
    let gate = |gate: &str, unit: &str, count: u64| {
        bench_trace::exact("core removed sealed", gate, unit, count, 0)
    };
    for churn in Churn::ALL {
        for offline in [false, true] {
            std::fs::remove_dir_all(dir).ok();
            let wrong = churned((pack, program, dir), churn, offline);
            let name = churn.name().0;
            let wrong = wrong.map_err(|error| format!("{name}: {error}"))?;
            let reach = if offline { "offline" } else { "online" };
            pass &= gate(
                &format!("{name}, {reach}: reads and rows other than plain Convex's, and refusals"),
                "reads",
                wrong,
            );
        }
    }
    for (offline, reach) in [(false, "online"), (true, "offline")] {
        std::fs::remove_dir_all(dir).ok();
        let wrong = crossed((pack, program, dir), offline)?;
        pass &= gate(
            &format!(
                "a memo moved into a vault that seals nothing by a call that rewrites or removes its sealed texts, {reach}: ends other than EMBEDDED_INVALID_ARGUMENT to its caller, nothing written"
            ),
            "ends",
            wrong,
        );
    }
    pass &= paid((pack, program, dir))?;
    let (mut read, mut wrong) = (std::collections::BTreeSet::new(), 0);
    for first in [0, BOB] {
        for back in [0, BOB] {
            std::fs::remove_dir_all(dir).ok();
            let (linked, late) = raced((pack, program, dir), first, back)?;
            read.extend(linked);
            wrong += late;
        }
    }
    std::fs::remove_dir_all(dir).ok();
    pass &= gate(
        "a new sealed text and a co-member's removal of the old one, over their link alone: values read past the first, whoever called first",
        "values",
        read.len().saturating_sub(1) as u64,
    );
    pass &= gate(
        "and once each is back, reads and rows other than the write the deployment took last",
        "reads",
        wrong,
    );
    Ok(pass)
}
