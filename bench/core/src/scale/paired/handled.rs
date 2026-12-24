//! `handled <bench pack> <socket> [dir]`: a removed member's sealed write that the application's
//! authorization still admits, over the bench application's deployment in process as `paired.rs`
//! plays it (docs/spec/sync/keys.yaml, Ordered, Appended, Sender). Alice creates a sealed vault and
//! invites Bob by link; Bob unlocks it and seats himself. Offline, Bob sets the vault's secret's pay
//! (`vaults:repay`, which checks no membership), his first write under its generation, so its
//! sender record is drawn unfiled; Alice removes him from the vault. Back online, his record's
//! append is refused `removed`, which ends it and its hold, his push goes out, and the deployment
//! refuses it `moved`, as no record it files names the envelope's sender: his device keeps that
//! refusal as a `rejected` revision of the secret and sends it no more, though he reconnects. A
//! member who sealed under the previous Key while a rotation landed seals again under the newest
//! and is applied; so is a member removed and seated again from another device of his account,
//! whose offline write lands once. A removed member's write under a record he filed before his
//! removal is refused too: the removal owes its Remove and a fresh `Key` together, so the newest
//! Key no longer names his record (docs/spec/sync/keys.yaml, Generation).

use std::path::Path;
use std::process::ExitCode;

use bench_driver::scale::driver::{base64, unbase64};
use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::ordered::{
    apart, booted, filed, member, opened, pay, repay, seated, stock, text, watch,
};
use super::{Driven, Peer, World, object};
use crate::scale::scratch;

const ITEM: &str = "core sealed handle";
const WRITE: &str = "vaults:repay";
const RUN: &str = "handled";
/// Alice's watch of the secret she moves.
const SECRET: u32 = 9_104;
/// Bob's watch of the vault's sealed files.
const FILES: u32 = 9_105;
/// Bob's watch of the forged secret he copies.
const FORGED: u32 = 9_106;
const COPY: &str = "vaults:copy";

/// What the deployment and Bob's device show of his refused write.
struct Kept {
    /// The deployment's refusals of his pushed write, each one push of it.
    refusals: usize,
    /// The reason the newest revision of the secret on his device names.
    reason: Option<String>,
}

fn refusals(world: &mut World) -> Result<usize, String> {
    Ok(world
        .socket
        .rejected()?
        .iter()
        .filter(|record| record["path"].as_str() == Some(WRITE))
        .count())
}

fn kept(world: &mut World, secret: &Value) -> Result<Kept, String> {
    let refusals = refusals(world)?;
    let history = world.call(
        1,
        CallKind::Query,
        "vaults:history",
        &object(&[("secret", secret.clone())]),
    )?;
    let newest = match history.get("page") {
        Some(Value::Array(revisions)) => revisions.first().cloned(),
        _ => None,
    };
    let reason = newest
        .filter(|revision| revision.get("origin").and_then(Value::as_str) == Some("rejected"))
        .map(|revision| {
            revision
                .get("data")
                .and_then(|data| data.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("no reason")
                .to_owned()
        });
    Ok(Kept { refusals, reason })
}

/// The deployment's sealed pay of the secret.
fn paid(world: &mut World, secret: &Value) -> Result<serde_json::Value, String> {
    world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["_id"].as_str() == secret.as_str())
        .map(|row| row["pay"].clone())
        .ok_or_else(|| "the deployment holds no secret".to_owned())
}

/// The generations the deployment's keyrings hold, every keyring's: the bench application's own
/// `entries` table shadows the component's there.
fn keys(world: &mut World) -> Result<u64, String> {
    Ok(world
        .socket
        .rows("keyrings")?
        .iter()
        .filter_map(|keyring| keyring["generations"].as_u64())
        .sum())
}

fn played(pack: &str, program: &str, dir: &Path) -> Result<(Kept, Kept), String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    let secret = vault.secret.clone();
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 2.0)?;
    removed(&mut world, &vault.local, bob)?;
    world.network(1, true)?;
    let first = kept(&mut world, &secret)?;
    world.network(1, false)?;
    world.network(1, true)?;
    let again = kept(&mut world, &secret)?;
    Ok((first, again))
}

/// Whether the rotation landed while Bob was offline, his write's refusals and whether the
/// deployment holds his write.
struct Rotated {
    keyed: bool,
    refusals: usize,
    applied: bool,
}

/// Bob, who files his sender record online, seals offline under the generation he holds while
/// Alice removes Carol and seals, so a new `Key` lands: his write is applied, as it is with no
/// check.
fn rotated(pack: &str, program: &str, dir: &Path) -> Result<Rotated, String> {
    let mut world = booted(pack, program, dir, &["bob", "carol"])?;
    let vault = opened(&mut world, 2, RUN)?;
    let carol = member(&mut world, &vault.local, "carol")?;
    repay(&mut world, 1, &vault, RUN, 2.0)?;
    world.settle()?;
    let filed = paid(&mut world, &vault.secret)?;
    let before = keys(&mut world)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 3.0)?;
    removed(&mut world, &vault.local, carol)?;
    // docs/spec/sync/keys.yaml, Generation: the removal's `Key` lands before Alice's next seal.
    stock(&mut world, &vault.local, 1.0, 5.0)?;
    world.settle()?;
    let keyed = keys(&mut world)? > before;
    world.network(1, true)?;
    let refusals = refusals(&mut world)?;
    let applied = paid(&mut world, &vault.secret)? != filed;
    Ok(Rotated {
        keyed,
        refusals,
        applied,
    })
}

/// Bob's write's refusals and whether the deployment holds it.
struct Landed {
    refusals: usize,
    applied: bool,
}

fn removed(world: &mut World, vault: &Value, bob: String) -> Result<(), String> {
    world.call(
        0,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[("vault", vault.clone()), ("user", Value::String(bob))]),
    )?;
    world.settle()
}

/// Bob files his sender record online, then seals offline under it while Alice removes him and
/// seals nothing more.
fn prior(pack: &str, program: &str, dir: &Path) -> Result<Landed, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    repay(&mut world, 1, &vault, RUN, 2.0)?;
    world.settle()?;
    let filed = paid(&mut world, &vault.secret)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 3.0)?;
    removed(&mut world, &vault.local, bob)?;
    world.network(1, true)?;
    let refusals = refusals(&mut world)?;
    let applied = paid(&mut world, &vault.secret)? != filed;
    Ok(Landed { refusals, applied })
}

/// What the deployment did with a write whose value its author's device cannot seal again.
struct Looped {
    /// The world quieted, every push answered at last.
    settled: Result<(), String>,
    refusals: usize,
}

/// Bob, seated through a rotation, copies a secret whose pay names his record under the previous
/// `Key` but does not authenticate, so his device opens it `Forged` and leaves it as it was: the
/// deployment answers `reseal` once, and his resend naming the handle is refused `moved`
/// (docs/spec/sync/keys.yaml, Resealed).
fn looped(pack: &str, program: &str, dir: &Path) -> Result<Looped, String> {
    let mut world = booted(pack, program, dir, &["bob", "carol"])?;
    let vault = opened(&mut world, 2, RUN)?;
    let carol = member(&mut world, &vault.local, "carol")?;
    repay(&mut world, 1, &vault, RUN, 2.0)?;
    world.settle()?;
    let forged = forged(&mut world, &vault.secret)?;
    removed(&mut world, &vault.local, carol)?;
    stock(&mut world, &vault.local, 1.0, 5.0)?;
    world.settle()?;
    let secret = object(&[("secret", forged.clone())]);
    watch(&mut world, 1, FORGED, "vaults:secret", &secret)?;
    world.settle()?;
    let settled = world
        .call(
            1,
            CallKind::Mutation,
            COPY,
            &object(&[("secret", forged), ("vault", vault.hosted)]),
        )
        .and_then(|_| world.settle());
    let refusals = world
        .socket
        .rejected()?
        .iter()
        .filter(|record| record["path"].as_str() == Some(COPY))
        .count();
    Ok(Looped { settled, refusals })
}

/// The deployment's secret stored again, its pay's last byte flipped, so it names its sender's
/// record and does not authenticate: the new secret's id.
fn forged(world: &mut World, secret: &Value) -> Result<Value, String> {
    let mut row = world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["_id"].as_str() == secret.as_str())
        .ok_or("the deployment holds no secret")?;
    let mut pay = unbase64(row["pay"]["$bytes"].as_str().ok_or("a pay is no bytes")?);
    if let Some(last) = pay.last_mut() {
        *last = !*last;
    }
    let named = row.as_object_mut().ok_or("a row is no object")?;
    named.remove("_id");
    named.remove("_creationTime");
    named.remove("embedded");
    row["pay"] = serde_json::json!({ "$bytes": base64(&pay) });
    row["n"] = serde_json::json!(7.0);
    world.socket.insert("secrets", &[row])?;
    world.settle()?;
    world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["n"] == 7.0)
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or_else(|| "the forged secret is not stored".to_owned())
}

/// Bob's laptop, device 2, on his account once his phone approves it.
fn laptop(world: &mut World, pack: &str, dir: &Path) -> Result<(), String> {
    let mut laptop = Peer::new("bob", 3, Driven::apart(pack, &dir.join("bob-laptop"))?);
    laptop.boot()?;
    world.peers.push(laptop);
    world.settle()?;
    let state = world.call(2, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let request = state
        .get("request")
        .and_then(Value::as_str)
        .ok_or("bob's laptop asks no approval")?;
    world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(request.to_owned()))]),
    )?;
    world.settle()
}

/// Whether Alice's new vault landed with the secret she sealed under the root its own push carries,
/// and that push's refusals (docs/spec/sync/keys.yaml, Borne).
fn founded(pack: &str, program: &str, dir: &Path) -> Result<Landed, String> {
    let mut world = booted(pack, program, dir, &[])?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("pay", pay("alice", 1.0)),
        ]),
    )?;
    world.settle()?;
    let applied = world
        .socket
        .rows("secrets")?
        .iter()
        .any(|row| row["pay"]["$bytes"].is_string());
    let refusals = world.socket.rejected()?.len();
    Ok(Landed { refusals, applied })
}

/// A sealed write of Bob's phone, offline beside his laptop.
struct Copied {
    /// The deployment holds the write while the phone is still offline.
    carried: bool,
    /// It holds it once the phone is back.
    landed: bool,
    refusals: usize,
}

/// Bob's phone, offline and linked to his online laptop, seals under a sender record the deployment
/// has filed (`filed`) or has not (docs/spec/sync/peers.yaml, Carried; docs/spec/sync/keys.yaml, Ordered).
fn copied(pack: &str, program: &str, dir: &Path, filed: bool) -> Result<Copied, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    laptop(&mut world, pack, dir)?;
    if filed {
        repay(&mut world, 1, &vault, RUN, 2.0)?;
        world.settle()?;
    }
    let first = paid(&mut world, &vault.secret)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 3.0)?;
    world.settle()?;
    let carried = paid(&mut world, &vault.secret)? != first;
    world.network(1, true)?;
    Ok(Copied {
        carried,
        landed: paid(&mut world, &vault.secret)? != first,
        refusals: refusals(&mut world)?,
    })
}

/// Bob, offline on his phone, seals under the generation he holds while Alice removes him; his
/// laptop, the same account, approved by the phone, unlocks her next invite and seats him again before the phone
/// reconnects.
fn readded(pack: &str, program: &str, dir: &Path) -> Result<(Landed, Option<String>), String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    laptop(&mut world, pack, dir)?;
    let filed = paid(&mut world, &vault.secret)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 2.0)?;
    removed(&mut world, &vault.local, bob)?;
    seated(&mut world, 2, &vault.local)?;
    world.network(1, true)?;
    let kept = kept(&mut world, &vault.secret)?;
    let applied = paid(&mut world, &vault.secret)? != filed;
    Ok((
        Landed {
            refusals: kept.refusals,
            applied,
        },
        kept.reason,
    ))
}

/// A sealed write drawn in one vault whose secret stood in another once it was pushed.
struct Rehomed {
    /// The deployment took the member's write while the secret stood in the vault it sealed to.
    before: bool,
    /// The deployment took the move, whose mover sealed the pay again.
    moved: bool,
    /// The reasons the deployment refused the write for, one a push of it.
    refused: Vec<String>,
    /// The reason of the `rejected` revision its author's device keeps of it.
    kept: Option<String>,
    applied: bool,
}

/// Bob sets the pay of vault A's secret by `write`, then again offline, sealed to A, while Alice
/// moves the secret to a vault he is not in (docs/spec/fields/sealed.yaml, Audience).
fn rehomed(pack: &str, program: &str, dir: &Path, write: &str) -> Result<Rehomed, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let other = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String("elsewhere".to_owned())),
            ("pay", pay("alice", 1.0)),
        ]),
    )?;
    world.settle()?;
    let set = |world: &mut World, salary: f64| {
        world
            .call(
                1,
                CallKind::Mutation,
                write,
                &object(&[
                    ("secret", vault.secret.clone()),
                    ("vault", vault.hosted.clone()),
                    ("run", Value::String(RUN.to_owned())),
                    ("pay", pay("bob", salary)),
                ]),
            )
            .map(drop)
    };
    // Alice holds Bob's pay, so her move seals the envelope the row holds again.
    watch(
        &mut world,
        0,
        SECRET,
        "vaults:secret",
        &object(&[("secret", vault.secret.clone())]),
    )?;
    let first = paid(&mut world, &vault.secret)?;
    set(&mut world, 2.0)?;
    world.settle()?;
    let held = paid(&mut world, &vault.secret)?;
    world.network(1, false)?;
    set(&mut world, 3.0)?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:relocate",
        &object(&[
            ("secret", vault.secret.clone()),
            ("vault", Value::String(text(&other, "vault")?)),
        ]),
    )?;
    world.settle()?;
    let sealed = paid(&mut world, &vault.secret)?;
    world.network(1, true)?;
    let refused = world
        .socket
        .rejected()?
        .iter()
        .filter(|record| record["path"].as_str() == Some(write))
        .map(|record| record["reason"].as_str().unwrap_or("no reason").to_owned())
        .collect();
    Ok(Rehomed {
        before: held != first,
        moved: sealed != held,
        refused,
        kept: kept(&mut world, &vault.secret)?.reason,
        applied: paid(&mut world, &vault.secret)? != sealed,
    })
}

/// What device `at` answers in place of each file the vault's rows list and it opens none of.
fn unopened(world: &mut World, at: usize, vault: &Value) -> Result<(usize, Vec<String>), String> {
    let listing = object(&[("vault", vault.clone())]);
    watch(world, at, FILES, "vaults:attached", &listing)?;
    let listed = world.call(at, CallKind::Query, "vaults:attached", &listing)?;
    let Value::Array(rows) = &listed else {
        return Err(format!("vaults:attached answered {listed:?}"));
    };
    let mut unopened = Vec::new();
    for file in rows {
        let id = object(&[("id", Value::String(text(file, "file")?))]);
        // A device names a sealed file by its local URL once it opened it, else refuses the read.
        match world.loaded(at, CallKind::Query, "vaults:link", &id) {
            Ok(Some(Value::String(url))) if url.contains("/__convex_embedded/file/") => {}
            read => unopened.push(format!("{read:?}")),
        }
    }
    Ok((rows.len(), unopened))
}

/// What Alice's device answers in place of the file Bob names offline before she removes him, where `alone` never
/// linked to his (docs/spec/fields/sealed.yaml, Audience; docs/spec/sync/keys.yaml, Sender).
fn stranded(pack: &str, program: &str, dir: &Path, alone: bool) -> Result<Option<String>, String> {
    let mut world = World::open(program)?;
    if alone {
        world.apart.insert(1);
    }
    for (session, user) in [(1, "alice"), (2, "bob")] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    if world.links.is_empty() != alone {
        return Err(format!(
            "{} links where alone is {alone}",
            world.links.len()
        ));
    }
    world.network(1, false)?;
    filed(&mut world, 1, &vault, 0.0)?;
    removed(&mut world, &vault.local, bob)?;
    world.network(1, true)?;
    let (_, unopened) = unopened(&mut world, 0, &vault.local)?;
    Ok(unopened.into_iter().next())
}

/// What Bob's device answers in place of the opened file Alice names in the vault they share, or, where `moved`, names
/// in a vault he is not in and moves to theirs (docs/spec/fields/sealed.yaml, File, Audience).
fn attached(pack: &str, program: &str, dir: &Path, moved: bool) -> Result<Option<String>, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    if moved {
        let other = opened(&mut world, 0, "elsewhere")?;
        let row = filed(&mut world, 0, &other, 0.0)?;
        world.settle()?;
        world.call(
            0,
            CallKind::Mutation,
            "vaults:refile",
            &object(&[("row", row), ("vault", vault.local.clone())]),
        )?;
    } else {
        filed(&mut world, 0, &vault, 0.0)?;
    }
    world.settle()?;
    let (listed, unopened) = unopened(&mut world, 1, &vault.hosted)?;
    if listed == 0 {
        return Err("the vault lists no file".to_owned());
    }
    Ok(unopened.into_iter().next())
}

/// The `senders` index ranges and documents the pushes since `from` spent.
fn senders(world: &mut World, from: usize) -> Result<(u64, u64), String> {
    let pushes = world.socket.pushes()?;
    let spent = |kind: &str| {
        pushes
            .iter()
            .skip(from)
            .flat_map(|push| {
                push["tabled"][kind]
                    .as_object()
                    .cloned()
                    .into_iter()
                    .flatten()
            })
            .filter(|(table, _)| table.ends_with("senders"))
            .filter_map(|(_, count)| count.as_u64())
            .sum::<u64>()
    };
    Ok((spent("ranged"), spent("read")))
}

/// The `senders` ranges and documents a push of `count` sealed values of one sender spends, and a
/// push of none (`None`).
fn costed(world: &mut World, vault: &Value, count: Option<f64>) -> Result<(u64, u64), String> {
    let from = world.socket.pushes()?.len();
    match count {
        Some(count) => {
            stock(world, vault, count, 4.0)?;
            Value::Null
        }
        None => world.call(
            0,
            CallKind::Mutation,
            "vaults:seat",
            &object(&[
                ("vault", vault.clone()),
                ("seats", Value::Float64(1.0)),
                ("count", Value::Float64(0.0)),
            ]),
        )?,
    };
    world.settle()?;
    senders(world, from)
}

/// The senders reads of a push at 1 and 100 sealed values and at none.
fn cost(pack: &str, program: &str, dir: &Path) -> Result<[(u64, u64); 3], String> {
    let mut world = booted(pack, program, dir, &[])?;
    let vault = opened(&mut world, 0, RUN)?;
    Ok([
        costed(&mut world, &vault.local, Some(1.0))?,
        costed(&mut world, &vault.local, Some(100.0))?,
        costed(&mut world, &vault.local, None)?,
    ])
}

type Played = (
    [Rehomed; 2],
    [Copied; 2],
    [Option<String>; 4],
    Landed,
    (Kept, Kept),
    Rotated,
    Landed,
    (Landed, Option<String>),
    [(u64, u64); 3],
    Looped,
);

fn all(pack: &str, program: &str, dir: &Path) -> Result<Played, String> {
    Ok((
        [
            apart(dir, "rehomed", |dir| rehomed(pack, program, dir, WRITE))?,
            apart(dir, "rehomed-nested", |dir| {
                rehomed(pack, program, dir, "vaults:repayNested")
            })?,
        ],
        [
            apart(dir, "copied-filed", |dir| copied(pack, program, dir, true))?,
            apart(dir, "copied-unfiled", |dir| {
                copied(pack, program, dir, false)
            })?,
        ],
        [
            apart(dir, "attached", |dir| attached(pack, program, dir, false))?,
            apart(dir, "attached-moved", |dir| {
                attached(pack, program, dir, true)
            })?,
            apart(dir, "stranded", |dir| stranded(pack, program, dir, false))?,
            apart(dir, "stranded-alone", |dir| {
                stranded(pack, program, dir, true)
            })?,
        ],
        apart(dir, "founded", |dir| founded(pack, program, dir))?,
        apart(dir, "removed", |dir| played(pack, program, dir))?,
        apart(dir, "rotated", |dir| rotated(pack, program, dir))?,
        apart(dir, "prior", |dir| prior(pack, program, dir))?,
        apart(dir, "readded", |dir| readded(pack, program, dir))?,
        apart(dir, "cost", |dir| cost(pack, program, dir))?,
        apart(dir, "looped", |dir| looped(pack, program, dir))?,
    ))
}

fn counted(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// Whether the deployment refused each write sealed to a vault its row had left.
fn homed(rehomed: &[Rehomed; 2]) -> bool {
    let mut pass = true;
    for (
        Rehomed {
            before,
            moved,
            refused,
            kept,
            applied,
        },
        name,
    ) in rehomed.iter().zip([
        "a write sealed to a vault its row has left is refused moved",
        "a nested call's write sealed to a vault its row has left is refused moved",
    ]) {
        let count = counted(refused.len());
        let held = *before
            && *moved
            && !applied
            && refused.as_slice() == ["moved"]
            && kept.as_deref() == Some("moved");
        pass &= held;
        let bound = format!(
            "= 1, before {before}, moved {moved}, refused {refused:?}, kept {kept:?}, applied {applied}"
        );
        println!(
            "{}",
            gate(ITEM, name, "refusals", (1, 1), (count, count), &bound, held)
        );
    }
    pass
}

/// Whether each write of the offline phone landed once, by the laptop only where its record was filed.
fn handed(copied: &[Copied; 2]) -> bool {
    let mut pass = true;
    for (
        Copied {
            carried,
            landed,
            refusals,
        },
        (name, takes),
    ) in copied.iter().zip([
        (
            "a write under a filed sender record is carried by a peer",
            true,
        ),
        (
            "a write under an unfiled sender record waits for its author",
            false,
        ),
    ]) {
        let count = counted(*refusals);
        let held = *carried == takes && *landed && *refusals == 0;
        pass &= held;
        let bound = format!("= 0, carried {carried}, landed {landed}");
        println!(
            "{}",
            gate(ITEM, name, "refusals", (1, 1), (count, count), &bound, held)
        );
    }
    pass
}

/// Whether the write its device cannot seal again was refused once and the world quieted.
fn ended(looped: &Looped) -> bool {
    let count = counted(looped.refusals);
    let held = looped.settled.is_ok() && looped.refusals == 1;
    let bound = format!("= 1, settled {:?}", looped.settled);
    println!(
        "{}",
        gate(
            ITEM,
            "a resend whose value its device cannot seal again is refused moved, never answered reseal again",
            "refusals",
            (1, 1),
            (count, count),
            &bound,
            held,
        )
    );
    held
}

/// Whether the member read each file the rows of his vault name.
fn listed(attached: &[Option<String>; 4]) -> bool {
    let mut pass = true;
    for (unopened, name) in attached.iter().zip([
        "a member opens the sealed file a row of his vault names",
        "a member opens the sealed file of a row moved to his vault",
        "a member linked to a removed one opens each sealed file his late write leaves in the vault",
        "a member never linked to a removed one opens each sealed file his late write leaves in the vault",
    ]) {
        let held = unopened.is_none();
        pass &= held;
        let count = u64::from(!held);
        let bound = format!("= 0, unopened {unopened:?}");
        println!(
            "{}",
            gate(
                ITEM,
                name,
                "files unopened",
                (1, 1),
                (count, count),
                &bound,
                held
            )
        );
    }
    pass
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale handled <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "handled");
    let played = all(pack, program, &dir);
    let (
        rehomed,
        copied,
        attached,
        founded,
        (first, again),
        rotated,
        prior,
        (readded, reason),
        [one, hundred, none],
        looped,
    ) = match played {
        Ok(played) => played,
        Err(error) => {
            eprintln!("handled: {error}");
            return ExitCode::FAILURE;
        }
    };
    let rows = [
        (
            "a secret sealed under the root its own push carries is applied",
            "refusals",
            (1, 1),
            (counted(founded.refusals), counted(founded.refusals)),
            format!("= 0, applied {}", founded.applied),
            founded.refusals == 0 && founded.applied,
        ),
        (
            "a removed member's write its app admits is refused moved and kept rejected",
            "refusals",
            (1, 1),
            (counted(first.refusals), counted(first.refusals)),
            format!("= 1, kept {:?}", first.reason),
            first.refusals == 1 && first.reason.as_deref() == Some("moved"),
        ),
        (
            "the write so refused is never sent again, though its device reconnects",
            "refusals",
            (1, 1),
            (counted(again.refusals), counted(again.refusals)),
            format!("= {}, kept {:?}", first.refusals, again.reason),
            again.refusals == first.refusals && again.reason == first.reason,
        ),
        (
            "a member who sealed under the previous Key while a rotation landed is applied",
            "refusals",
            (1, 1),
            (counted(rotated.refusals), counted(rotated.refusals)),
            format!(
                "= 0, rotated {}, applied {}",
                rotated.keyed, rotated.applied
            ),
            rotated.keyed && rotated.refusals == 0 && rotated.applied,
        ),
        (
            "a removed member's write under a record he filed before his removal is refused moved",
            "refusals",
            (1, 1),
            (counted(prior.refusals), counted(prior.refusals)),
            format!("= 1, applied {}", prior.applied),
            prior.refusals == 1 && !prior.applied,
        ),
        (
            "a member removed and seated again from another device lands his offline write once",
            "refusals",
            (1, 1),
            (counted(readded.refusals), counted(readded.refusals)),
            format!("applied {}, kept {reason:?}", readded.applied),
            readded.applied && reason.is_none(),
        ),
        (
            "a push of sealed values of one sender reads one senders range, at 1 and 100 values",
            "senders ranges",
            (1, 100),
            (one.0, hundred.0),
            format!("= 1 (documents {} and {})", one.1, hundred.1),
            one.0 == 1 && hundred.0 == 1,
        ),
        (
            "a push with nothing sealed reads no senders range",
            "senders ranges",
            (0, 0),
            (none.0, none.0),
            "= 0".to_owned(),
            none.0 == 0,
        ),
    ];
    let mut pass = homed(&rehomed) & handed(&copied) & listed(&attached) & ended(&looped);
    for (name, unit, sizes, at, bound, held) in rows {
        pass &= held;
        println!("{}", gate(ITEM, name, unit, sizes, at, &bound, held));
    }
    ExitCode::from(u8::from(!pass))
}
