//! `handled <bench pack> <socket> [dir]`: a removed member's sealed write that the application's
//! authorization still admits, over the bench application's deployment in process as `paired.rs`
//! plays it (docs/spec/sync/keys.yaml, Withheld, Appended, Sender). Alice creates a sealed vault and
//! invites Bob by link; Bob unlocks it and seats himself. Offline, Bob sets the vault's secret's pay
//! (`vaults:repay`, which checks no membership), his first write under its generation, so its
//! sender record is drawn unfiled; Alice removes him from the vault. Back online, his record's
//! append is refused `removed`, which his device keeps, and his push goes as a stub, refused with
//! no reason: his device keeps that refusal as a `rejected` revision of the secret and sends it no
//! more, though he reconnects. A
//! member who sealed under the previous Key while a rotation landed seals again under the newest
//! and is applied; so is a member removed and seated again from another device of his account,
//! whose offline write lands once. A removed member's write under a record he filed before his
//! removal is refused too: the removal owes its Remove and a fresh `Key` together, so the newest
//! Key no longer names his record (docs/spec/sync/keys.yaml, Generation). A write sealed to a vault
//! its row has left is refused where its author has no seat in the row's vault, and where he has one
//! it is sealed again to that vault or refused. A run no device can answer for is decided at once: a
//! value under a record its caller never filed is refused, and one it only carries over is taken.

use std::path::Path;
use std::process::ExitCode;

use bench_driver::scale::driver::{base64, unbase64};
use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::ordered::{
    apart, booted, filed, heard, member, opened, opens, pay, repay, seated, stock, text, watch,
};
use super::{App, Driven, Peer, World, object};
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
/// Bob's watch of the second vault he writes to, and Alice's of its memberships.
const BESIDE: u32 = 9_107;
const COPY: &str = "vaults:copy";

/// What the deployment and Bob's device show of his refused write.
#[derive(PartialEq, Eq)]
struct Kept {
    /// The deployment's refusals of his pushed write, each one push of it.
    refusals: usize,
    /// The code of the newest revision of the secret on his device, where it is `rejected`.
    code: Option<String>,
    /// The reason that revision names.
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
    let code = newest.as_ref().and_then(super::oracle::rejected);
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
    Ok(Kept {
        refusals,
        code,
        reason,
    })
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
/// check. Where `emptied`, his store empties before his push goes out, so it holds neither the
/// vault's keyring nor its row (docs/spec/sync/keys.yaml, Resealed).
fn rotated(pack: &str, program: &str, dir: &Path, emptied: bool) -> Result<Rotated, String> {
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
    if emptied {
        emptying(&mut world)?;
        world.settle()?;
    } else {
        world.network(1, true)?;
    }
    let refusals = refusals(&mut world)?;
    let applied = paid(&mut world, &vault.secret)? != filed;
    Ok(Rotated {
        keyed,
        refusals,
        applied,
    })
}

/// Bob's device relaunched online over a store its open emptied, its outbox kept
/// (docs/spec/storage/outbox.md, Recovery).
fn emptying(world: &mut World) -> Result<(), String> {
    world.relaunched(1, true, &mut |mut driven| {
        driven.unlaid()?;
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })
}

/// Bob's emptied device is answered `reseal`, then Alice removes him before it reads the keyring:
/// whether that wait ended (docs/spec/sync/keys.yaml, Resealed).
fn unseated(pack: &str, program: &str, dir: &Path) -> Result<Landed, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    let held = paid(&mut world, &vault.secret)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 2.0)?;
    emptying(&mut world)?;
    resealing(&mut world, |world| {
        let hosted = |world: &mut World, app: App| {
            if let Some(peer) = world.peers.get_mut(1) {
                peer.app = app;
            }
        };
        // A host that takes no turn keeps the frames its core wrote.
        hosted(world, App::Background);
        let removed = removed(world, &vault.local, bob);
        hosted(world, App::Foreground);
        removed
    })?;
    Ok(Landed {
        refusals: refusals(&mut world)?,
        applied: paid(&mut world, &vault.secret)? != held,
    })
}

/// The world settled, `act` run once Bob's device was answered on its push of the write, before the
/// deployment answers what that answer had it ask.
fn resealing(
    world: &mut World,
    act: impl FnOnce(&mut World) -> Result<(), String>,
) -> Result<(), String> {
    let mut act = Some(act);
    world.socket.hearing = Some(2);
    world.socket.heard = Some(Vec::new());
    world.settle_each(super::ROUNDS, &mut |world| {
        let pushed = (world.socket.heard.iter().flatten()).any(|frame| frame.contains(WRITE));
        match act.take_if(|_| pushed) {
            Some(act) => act(world),
            None => Ok(()),
        }
    })?;
    if act.is_some() {
        return Err("bob's device pushed nothing".to_owned());
    }
    Ok(())
}

/// What ends a device's wait for the log a `reseal` names.
#[derive(Clone, Copy)]
enum Ends {
    /// The deployment fails its read of the audience's keyring.
    Refused,
    /// The log it is answered splits.
    Split,
    /// Its own keys do not load.
    Failed,
    /// Its slot holds bytes that are no seed, at every open.
    Seedless,
}

/// Bob's device is answered `reseal` and, as `ends` says, never holds the generation it names:
/// whether his push was sent again and refused, the value the deployment held standing
/// (docs/spec/sync/keys.yaml, Resealed).
fn ended_by(pack: &str, program: &str, dir: &Path, ends: Ends) -> Result<Fact, String> {
    let mut world = booted(pack, program, dir, &["bob", "carol"])?;
    let vault = opened(&mut world, 2, RUN)?;
    let carol = member(&mut world, &vault.local, "carol")?;
    if matches!(ends, Ends::Failed) {
        repay(&mut world, 1, &vault, RUN, 2.0)?;
        world.settle()?;
    }
    let held = paid(&mut world, &vault.secret)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 3.0)?;
    world.call(1, CallKind::Mutation, "notes:create", &object(&[]))?;
    if matches!(ends, Ends::Failed | Ends::Seedless) {
        removed(&mut world, &vault.local, carol)?;
        stock(&mut world, &vault.local, 1.0, 5.0)?;
        world.settle()?;
        if matches!(ends, Ends::Seedless) {
            for seed in world.peer_mut(1)?.slots.values_mut() {
                seed.truncate(31);
            }
        }
        world.relaunched(1, true, &mut |mut driven| {
            if matches!(ends, Ends::Failed) {
                driven.unpinned()?;
            }
            driven.relaunch_between(true, &|_| Ok(()))?;
            Ok(driven)
        })?;
    } else {
        emptying(&mut world)?;
    }
    resealing(&mut world, |world| match ends {
        Ends::Refused => world.socket.fail(Some("_embedded/keyrings:reads")),
        Ends::Split => {
            let row = vault.local.as_str().ok_or("a vault is no id")?;
            world.socket.fork(row)
        }
        Ends::Failed | Ends::Seedless => Ok(()),
    })?;
    world.socket.fail(None)?;
    let refusals = refusals(&mut world)?;
    let applied = paid(&mut world, &vault.secret)? != held;
    let sealed = matches!(ends, Ends::Failed);
    let went = world.socket.rows("notes")?.len();
    let kept = world.call(1, CallKind::Query, "vaults:refusedCount", &object(&[]))?;
    let ended = usize::from(!sealed);
    // docs/spec/fields/sealed.yaml, Unkeyed: keys that failed to load end a read's wait.
    let read = world.call(1, CallKind::Query, "vaults:refusedPays", &object(&[]));
    let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]));
    let told = match ends {
        Ends::Seedless => {
            (state.as_ref().err()).is_some_and(|err| err.contains("EMBEDDED_INVARIANT"))
        }
        Ends::Refused | Ends::Split | Ends::Failed => true,
    };
    Ok((
        refusals == ended
            && kept == counts(ended)
            && applied == sealed
            && went == 1
            && read.is_ok()
            && told,
        format!(
            "refused {refusals}, kept {kept:?}, applied {applied}, the write behind it landed {went}, read {:?}, keys {:?}",
            read.err(),
            state.err()
        ),
    ))
}

/// `count` as a query answers it.
fn counts(count: usize) -> Value {
    Value::Float64(f64::from(u32::try_from(count).unwrap_or(u32::MAX)))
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

/// The records each push of `frames` carries.
fn carries(frames: &[String]) -> Vec<usize> {
    frames
        .iter()
        .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok())
        .filter(|frame| frame["udfPath"].as_str() == Some("embedded:push"))
        .filter_map(|frame| {
            let records = frame["args"][0]["request"]["records"].as_array()?;
            Some(records.len())
        })
        .collect()
}

/// Bob, offline, seals a new pay in one vault, in a second and in the first again, and one push
/// carries all three. Alice re-keyed the second meanwhile, removing Bob from it, or Carol where
/// `stays`: the record behind the first is decided by its own handle, and the one behind it lands
/// (docs/spec/sync/keys.yaml, Resealed; docs/spec/sync/push.yaml, Batch).
fn batched(pack: &str, program: &str, dir: &Path, stays: bool) -> Result<Fact, String> {
    let mut world = booted(pack, program, dir, &["bob", "carol"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let second = opened(&mut world, 2, "elsewhere")?;
    let secret = object(&[("secret", second.secret.clone())]);
    watch(&mut world, 1, SECRET, "vaults:secret", &secret)?;
    let named = object(&[("vault", second.hosted.clone())]);
    watch(&mut world, 1, BESIDE, "vaults:named", &named)?;
    let members = object(&[("vault", second.local.clone())]);
    watch(&mut world, 0, BESIDE, "vaults:members", &members)?;
    let out = member(
        &mut world,
        &second.local,
        if stays { "carol" } else { "bob" },
    )?;
    repay(&mut world, 1, &vault, RUN, 2.0)?;
    repay(&mut world, 1, &second, RUN, 2.0)?;
    world.settle()?;
    let was = [
        paid(&mut world, &vault.secret)?,
        paid(&mut world, &second.secret)?,
    ];
    let before = keys(&mut world)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 3.0)?;
    repay(&mut world, 1, &second, RUN, 3.0)?;
    repay(&mut world, 1, &vault, RUN, 4.0)?;
    removed(&mut world, &second.local, out)?;
    stock(&mut world, &second.local, 1.0, 5.0)?;
    world.settle()?;
    let keyed = keys(&mut world)? > before;
    let frames = heard(&mut world, 1, |world| world.network(1, true))?;
    let carried = carries(&frames);
    let landed = [
        paid(&mut world, &vault.secret)? != was[0],
        paid(&mut world, &second.secret)? != was[1],
    ];
    let last = opens(&mut world, 0, &vault.secret, 4.0);
    let reasons: Vec<String> = (world.socket.rejected()?.iter())
        .map(|record| record["reason"].as_str().unwrap_or("no reason").to_owned())
        .collect();
    let refused: &[&str] = if stays { &[] } else { &["moved"] };
    let pushes: &[usize] = if stays { &[3, 2] } else { &[3] };
    Ok((
        keyed && carried == pushes && landed == [true, stays] && last && reasons == refused,
        format!(
            "keyed {keyed}, records a push {carried:?}, landed {landed:?}, the last opens {last}, refused {reasons:?}"
        ),
    ))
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
/// has filed (`filed`) or has not (docs/spec/sync/peers.yaml, Carried; docs/spec/sync/keys.yaml, Withheld).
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

/// What Bob's device answers in place of the opened file Alice names in the vault they share
/// (docs/spec/fields/sealed.yaml, File).
fn attached(pack: &str, program: &str, dir: &Path) -> Result<Option<String>, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    filed(&mut world, 0, &vault, 0.0)?;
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
    [Option<String>; 3],
    Landed,
    (Kept, Kept),
    [Rotated; 2],
    [Landed; 2],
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
            apart(dir, "attached", |dir| attached(pack, program, dir))?,
            apart(dir, "stranded", |dir| stranded(pack, program, dir, false))?,
            apart(dir, "stranded-alone", |dir| {
                stranded(pack, program, dir, true)
            })?,
        ],
        apart(dir, "founded", |dir| founded(pack, program, dir))?,
        apart(dir, "removed", |dir| played(pack, program, dir))?,
        [
            apart(dir, "rotated", |dir| rotated(pack, program, dir, false))?,
            apart(dir, "rotated-emptied", |dir| {
                rotated(pack, program, dir, true)
            })?,
        ],
        [
            apart(dir, "prior", |dir| prior(pack, program, dir))?,
            apart(dir, "unseated", |dir| unseated(pack, program, dir))?,
        ],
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

/// Whether each write under the previous `Key`, and each of an emptied store, was decided once.
fn resumed(rotated: &[Rotated; 2], unseated: &Landed) -> bool {
    let mut pass = true;
    let applied = |rotated: &Rotated, name| {
        (
            name,
            rotated.refusals,
            format!(
                "= 0, rotated {}, applied {}",
                rotated.keyed, rotated.applied
            ),
            rotated.keyed && rotated.refusals == 0 && rotated.applied,
        )
    };
    let [online, restored] = rotated;
    for (name, count, bound, held) in [
        applied(
            online,
            "a member who sealed under the previous Key while a rotation landed is applied",
        ),
        applied(
            restored,
            "a member's write under the previous Key is sealed again and applied though his store emptied before its push",
        ),
        (
            "a member removed while his emptied device waits to seal again is refused moved, never waiting for ever",
            unseated.refusals,
            format!("= 1, applied {}", unseated.applied),
            unseated.refusals == 1 && !unseated.applied,
        ),
    ] {
        pass &= held;
        let count = counted(count);
        println!(
            "{}",
            gate(ITEM, name, "refusals", (1, 1), (count, count), &bound, held)
        );
    }
    pass
}

/// Whether a row's fact held, and what was seen of it.
type Fact = (bool, String);

/// Bob, through a client with no store, writes a secret's pay under a sender record no keyring
/// files, a member and then removed: whether the deployment refused each, the first as a lost record
/// and the second `moved` (docs/spec/sync/keys.yaml, Resealed).
fn hosted(pack: &str, program: &str, dir: &Path) -> Result<Fact, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    let held = paid(&mut world, &vault.secret)?;
    let mut pay = unbase64(held["$bytes"].as_str().ok_or("a pay is no bytes")?);
    // The handle follows the version and the generation, one byte each here
    // (docs/spec/fields/sealed.yaml, Envelope).
    let handle = pay.get_mut(2..10).ok_or("a pay holds no handle")?;
    for byte in handle {
        *byte = !*byte;
    }
    let args = serde_json::json!({
        "secret": vault.secret.as_str(),
        "vault": vault.hosted.as_str(),
        "run": RUN,
        "pay": { "$bytes": base64(&pay) },
    });
    let session = world.peer(1)?.session;
    let ran = |world: &mut World| {
        world.socket.seat(session);
        world.socket.write(WRITE, &args).err().unwrap_or_default()
    };
    let seated = ran(&mut world);
    removed(&mut world, &vault.local, bob)?;
    let left = ran(&mut world);
    let applied = paid(&mut world, &vault.secret)? != held;
    let refused = |answer: &str| answer.contains("EMBEDDED_REJECTED");
    let moved = |answer: &str| answer.contains("\"reason\":\"moved\"");
    Ok((
        !applied && refused(&seated) && !moved(&seated) && refused(&left) && moved(&left),
        format!("applied {applied}, seated {seated:?}, removed {left:?}"),
    ))
}

/// The deployment replaces a secret whole, its pay sealed before a rotation carried over
/// (docs/spec/sync/keys.yaml, Resealed).
fn carried(pack: &str, program: &str, dir: &Path) -> Result<Fact, String> {
    let mut world = booted(pack, program, dir, &["bob", "carol"])?;
    let vault = opened(&mut world, 2, RUN)?;
    let carol = member(&mut world, &vault.local, "carol")?;
    let before = keys(&mut world)?;
    removed(&mut world, &vault.local, carol)?;
    stock(&mut world, &vault.local, 1.0, 5.0)?;
    world.settle()?;
    let rotated = keys(&mut world)? > before;
    let ran = world.socket.write(
        "vaults:replaced",
        &serde_json::json!({ "secret": vault.secret.as_str(), "n": 9.0 }),
    );
    world.settle()?;
    let applied = (world.socket.rows("secrets")?.iter())
        .any(|row| row["_id"].as_str() == vault.secret.as_str() && row["n"] == 9.0);
    Ok((
        rotated && applied,
        format!("rotated {rotated}, applied {applied}, answered {ran:?}"),
    ))
}

/// Alice moves a secret sealed before a rotation to another vault and back in one hosted run,
/// straight and by a nested call, then has a run do so to a new secret it gives the same bytes: the
/// first two leave the pay as they found it and land, the third writes it and is refused `moved`
/// (docs/spec/sync/keys.yaml, Resealed).
fn ferried(pack: &str, program: &str, dir: &Path) -> Result<Fact, String> {
    let mut world = booted(pack, program, dir, &["bob", "carol"])?;
    let vault = opened(&mut world, 2, RUN)?;
    let carol = member(&mut world, &vault.local, "carol")?;
    let into = opened(&mut world, 1, "elsewhere")?;
    let before = keys(&mut world)?;
    removed(&mut world, &vault.local, carol)?;
    stock(&mut world, &vault.local, 1.0, 5.0)?;
    world.settle()?;
    let rotated = keys(&mut world)? > before;
    let held = paid(&mut world, &vault.secret)?;
    let count = world.socket.rows("secrets")?.len();
    let mut answers = Vec::new();
    for (kind, n) in [("straight", 21.0), ("nested", 22.0), ("fresh", 23.0)] {
        world.socket.seat(1);
        let args = serde_json::json!({
            "secret": vault.secret.as_str(),
            "vault": into.hosted.as_str(),
            "n": n,
            "kind": kind,
        });
        let answer = (world.socket.write("vaults:ferry", &args).err()).unwrap_or_default();
        let landed = (world.socket.rows("secrets")?.iter()).any(|row| {
            row["n"] == n && row["vault"].as_str() == vault.hosted.as_str() && row["pay"] == held
        });
        answers.push((landed, answer.contains("\"reason\":\"moved\"")));
    }
    let same = world.socket.rows("secrets")?.len() == count;
    Ok((
        rotated && same && answers == [(true, false), (true, false), (false, true)],
        format!("rotated {rotated}, no row added {same}, (landed, moved) {answers:?}"),
    ))
}

/// Bob's phone seals offline, his laptop removes the phone from his account and the phone's store
/// empties, so no key of his account comes to it: whether its write is refused, the world quiet
/// (docs/spec/sync/keys.yaml, Resealed).
fn locked(pack: &str, program: &str, dir: &Path) -> Result<Fact, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    laptop(&mut world, pack, dir)?;
    let held = paid(&mut world, &vault.secret)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 2.0)?;
    let listed = world.call(2, CallKind::Query, "_embedded/keys:devices", &object(&[]))?;
    let phone = (listed.as_array().into_iter().flatten())
        .find(|device| device.get("current") == Some(&Value::Boolean(false)))
        .and_then(|device| device.get("device"))
        .cloned()
        .ok_or("bob's laptop lists no other device")?;
    world.call(
        2,
        CallKind::Mutation,
        "_embedded/keys:remove",
        &object(&[("device", phone)]),
    )?;
    world.settle()?;
    emptying(&mut world)?;
    world.settle()?;
    let refusals = refusals(&mut world)?;
    let applied = paid(&mut world, &vault.secret)? != held;
    let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let kind = text(&state, "kind")?;
    Ok((
        refusals == 1 && !applied && kind == "locked",
        format!("= 1, refused {refusals}, applied {applied}, keys {kind}"),
    ))
}

/// Bob, a member of both vaults, sets a secret's pay offline, sealed to the vault Alice then moves
/// it out of, and returns: whether his write landed, sealed again, or was refused `moved` and kept,
/// and the vault it moved to, whose member Carol was never in the old one, opens what stands
/// (docs/spec/fields/sealed.yaml, Audience; docs/spec/sync/keys.yaml, Resealed).
fn returned(pack: &str, program: &str, dir: &Path) -> Result<Fact, String> {
    let mut world = booted(pack, program, dir, &["bob", "carol"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let into = opened(&mut world, 2, "elsewhere")?;
    let secret = object(&[("secret", vault.secret.clone())]);
    watch(&mut world, 0, SECRET, "vaults:secret", &secret)?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, RUN, 3.0)?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:relocate",
        &object(&[("secret", vault.secret.clone()), ("vault", into.local)]),
    )?;
    world.settle()?;
    let sealed = paid(&mut world, &vault.secret)?;
    let stood = (world.socket.rows("secrets")?.iter()).any(|row| {
        row["_id"].as_str() == vault.secret.as_str()
            && row["vault"].as_str() == into.hosted.as_str()
    });
    world.network(1, true)?;
    let kept = kept(&mut world, &vault.secret)?;
    let applied = paid(&mut world, &vault.secret)? != sealed;
    watch(&mut world, 2, SECRET, "vaults:secret", &secret)?;
    let salary = if applied { 3.0 } else { 1.0 };
    let read = [0, 2].map(|at| opens(&mut world, at, &vault.secret, salary));
    let ended = if applied {
        kept.refusals == 0 && kept.reason.is_none()
    } else {
        kept.refusals == 1 && kept.reason.as_deref() == Some("moved")
    };
    Ok((
        stood && ended && read == [true, true],
        format!(
            "moved {stood}, applied {applied}, refused {}, kept {:?}, alice and carol open it {read:?}",
            kept.refusals, kept.reason
        ),
    ))
}

/// The deployment moves a memo Alice sealed in one vault to another, writing its vault alone: by a
/// call of hers, which has a seat in both, straight and nested, and by its own mutation as she, as
/// Bob, who has none in the other, and as no one runs it. No envelope enters a vault it was not
/// sealed to, whichever run wrote the vault (docs/spec/fields/sealed.yaml, Audience).
fn placed(pack: &str, program: &str, dir: &Path) -> Result<Fact, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let into = opened(&mut world, 0, "elsewhere")?;
    let memo = memo(&mut world, &vault.local)?;
    let args = serde_json::json!({ "memo": memo, "vault": into.hosted.as_str() });
    let before = world.socket.rows("memos")?;
    let mut answers = Vec::new();
    for (session, path) in [
        (1, "vaults:move"),
        (1, "vaults:moveNested"),
        (1, "vaults:place"),
        (2, "vaults:place"),
        (0, "vaults:place"),
    ] {
        world.socket.seat(session);
        let answer = world.socket.write(path, &args).err().unwrap_or_default();
        let refused =
            answer.contains("EMBEDDED_REJECTED") && answer.contains("\"reason\":\"moved\"");
        answers.push(format!("{path} as {session} refused {refused}"));
    }
    let stands = world.socket.rows("memos")? == before;
    let refused = answers.iter().all(|answer| answer.ends_with("true"));
    Ok((
        stands && refused,
        format!("stands {stands}, {}", answers.join(", ")),
    ))
}

/// Alice's memo of `vault`, by the id the deployment gave it.
fn memo(world: &mut World, vault: &Value) -> Result<String, String> {
    world.call(
        0,
        CallKind::Mutation,
        "vaults:memo",
        &object(&[
            ("vault", vault.clone()),
            ("n", Value::Float64(0.0)),
            ("text", Value::String("memo".to_owned())),
        ]),
    )?;
    world.settle()?;
    (world.socket.rows("memos")?.iter())
        .find(|row| row["n"] == 0.0)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or_else(|| "the deployment holds no memo".to_owned())
}

/// The deployment's answers asking a device to seal a write again.
fn reseals(frames: &[String]) -> usize {
    let asked = |frame: &&String| frame.contains("\"reseal\"");
    frames.iter().filter(asked).count()
}

/// Alice, offline, makes a vault, by a call that seals a value under its root (`sealing`) or one that
/// roots it alone, and pays two secrets in it by calls behind that one. Back online every write lands
/// as she sealed it, though her first push's answer is lost and it goes again (`resent`)
/// (docs/spec/sync/keys.yaml, Borne, Withheld; docs/spec/sync/push.yaml, Batch).
fn begun(world: &mut World, sealing: bool, resent: bool) -> Result<Fact, String> {
    world.network(0, false)?;
    let mut paid = Vec::new();
    let vault = if sealing {
        let args = [
            ("run", Value::String(RUN.to_owned())),
            ("pay", pay("alice", 1.0)),
        ];
        let made = world.call(0, CallKind::Mutation, "vaults:create", &object(&args))?;
        paid.push((Value::String(text(&made, "secret")?), 1.0));
        Value::String(text(&made, "vault")?)
    } else {
        let args = [
            ("seats", Value::Float64(1.0)),
            ("count", Value::Float64(0.0)),
        ];
        world.call(0, CallKind::Mutation, "vaults:rooted", &object(&args))?
    };
    for salary in [2.0, 3.0] {
        let args = [("vault", vault.clone()), ("pay", pay("alice", salary))];
        let secret = world.call(0, CallKind::Mutation, "vaults:entrust", &object(&args))?;
        paid.push((secret, salary));
    }
    let session = world.peers.first().ok_or("no alice")?.session;
    let frames = heard(world, 0, |world| {
        if resent {
            world.socket.withhold("embedded:push");
        }
        world.network(0, true)?;
        if !resent {
            return Ok(());
        }
        if world.socket.withholds() == 0 {
            return Err("alice's push was never sent".to_owned());
        }
        world.socket.seat(session);
        world.socket.unheard()?;
        world.refuse(0, true)?;
        world.refuse(0, false)
    })?;
    let carried = carries(&frames);
    let reseals = reseals(&frames);
    let landed = (world.socket.rows("secrets")?.iter())
        .filter(|row| row["pay"]["$bytes"].is_string())
        .count();
    let refused = world.socket.rejected()?.len();
    let opened = (paid.iter())
        .filter(|(secret, salary)| opens(world, 0, secret, *salary))
        .count();
    let count = paid.len();
    Ok((
        landed == count && opened == count && refused == 0 && reseals == 0,
        format!(
            "records a push {carried:?}, landed {landed} of {count}, opened {opened}, refused {refused}, asked to seal again {reseals}"
        ),
    ))
}

/// [`begun`], its vault made by a call that seals and by one that does not.
fn begins(pack: &str, program: &str, dir: &Path, resent: bool) -> Result<Fact, String> {
    let mut held = true;
    let mut bounds = Vec::new();
    for sealing in [true, false] {
        let name = if sealing { "sealing" } else { "rooting" };
        let (each, bound) = apart(dir, name, |dir| {
            begun(&mut booted(pack, program, dir, &[])?, sealing, resent)
        })?;
        held &= each;
        bounds.push(format!("{name}: {bound}"));
    }
    Ok((held, bounds.join("; ")))
}

/// Prints each gate a play of its own decides; whether all held.
fn decided(pack: &str, program: &str, dir: &Path) -> bool {
    type Play = fn(&str, &str, &Path) -> Result<Fact, String>;
    let plays: [(&str, &str, Play); 14] = [
        (
            "hosted",
            "a call the deployment runs lands no value sealed under a record its caller never filed",
            hosted,
        ),
        (
            "carried",
            "a row the deployment replaces after a rotation keeps the sealed value it carries over",
            carried,
        ),
        (
            "locked",
            "a write whose device no key of its account can reach is refused, never waiting for ever",
            locked,
        ),
        (
            "returned",
            "a member of both vaults whose late write is sealed to the one its row has left lands it readable to the other's members, or keeps it refused moved",
            returned,
        ),
        (
            "placed",
            "a run that moves a row to another vault and leaves its sealed value as it was is refused moved, whoever called it",
            placed,
        ),
        (
            "refused",
            "a write whose device waits to seal again and is refused the keyring's read is refused, never waiting for ever",
            |pack, program, dir| ended_by(pack, program, dir, Ends::Refused),
        ),
        (
            "split",
            "a write whose device waits to seal again and is answered a log that splits is refused, never waiting for ever",
            |pack, program, dir| ended_by(pack, program, dir, Ends::Split),
        ),
        (
            "failed",
            "a write whose device cannot load its keys to seal again is applied once its store is emptied and holds them, never waiting for ever",
            |pack, program, dir| ended_by(pack, program, dir, Ends::Failed),
        ),
        (
            "ferried",
            "a row a run moves away and back keeps the sealed value it left as it found it, and one the run inserts does not",
            ferried,
        ),
        (
            "seedless",
            "a write whose device waits to seal again, its slot holding no seed, is refused and kept, and the write behind it lands",
            |pack, program, dir| ended_by(pack, program, dir, Ends::Seedless),
        ),
        (
            "batched",
            "a removed member's write behind another in one push is refused moved, and the writes before and behind it land",
            |pack, program, dir| batched(pack, program, dir, false),
        ),
        (
            "batched-rotated",
            "a write under the previous Key behind another in one push is sealed again and applied, and so are the writes before and behind it",
            |pack, program, dir| batched(pack, program, dir, true),
        ),
        (
            "begun",
            "a vault made offline and the first sealed writes in it behind it all land, none refused or sealed again",
            |pack, program, dir| begins(pack, program, dir, false),
        ),
        (
            "begun-resent",
            "a vault made offline and the first sealed writes in it all land once though the push that carried its root goes again",
            |pack, program, dir| begins(pack, program, dir, true),
        ),
    ];
    let mut pass = true;
    for (name, row, play) in plays {
        let (held, bound) =
            apart(dir, name, |dir| play(pack, program, dir)).unwrap_or_else(|error| (false, error));
        pass &= held;
        let at = u64::from(!held);
        println!(
            "{}",
            gate(ITEM, row, "writes", (1, 1), (at, at), &bound, held)
        );
    }
    pass
}

/// Whether the member read each file the rows of his vault name.
fn listed(attached: &[Option<String>; 3]) -> bool {
    let mut pass = true;
    for (unopened, name) in attached.iter().zip([
        "a member opens the sealed file a row of his vault names",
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
    let decided = decided(pack, program, &dir);
    let played = all(pack, program, &dir);
    let (
        rehomed,
        copied,
        attached,
        founded,
        (first, again),
        rotated,
        [prior, unseated],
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
            "a removed member's write under a record the deployment refused is refused, naming no reason, and kept rejected",
            "refusals",
            (1, 1),
            (counted(first.refusals), counted(first.refusals)),
            format!("= 1, kept {:?} {:?}", first.code, first.reason),
            first.refusals == 1
                && first.code.as_deref() == Some("EMBEDDED_REJECTED")
                && first.reason.as_deref() == Some("no reason"),
        ),
        (
            "the write so refused is never sent again, though its device reconnects",
            "refusals",
            (1, 1),
            (counted(again.refusals), counted(again.refusals)),
            format!(
                "= {}, kept {:?} {:?}",
                first.refusals, again.code, again.reason
            ),
            again == first,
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
    let mut pass = decided
        & homed(&rehomed)
        & handed(&copied)
        & listed(&attached)
        & ended(&looped)
        & resumed(&rotated, &unseated);
    for (name, unit, sizes, at, bound, held) in rows {
        pass &= held;
        println!("{}", gate(ITEM, name, unit, sizes, at, &bound, held));
    }
    ExitCode::from(u8::from(!pass))
}
