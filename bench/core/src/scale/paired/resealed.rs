//! `resealed <pack> <socket> [dir]`: a call of `vaults:shelve` waiting at its barrier as a forward,
//! whose plain `pay` an update of the application seals before it is answered, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob, offline, labels a memo by a
//! call naming a row his device lacks, then labels it again by one his device runs. His app is
//! updated, relaunches and returns online. The device then sends no forward of the call and refuses
//! it at its barrier, so the memo stands under the label he gave it last, as plain Convex orders his
//! two calls (docs/spec/mutations/online.yaml, Barrier; `lean/Embedded/Decided.lean`, `ordered`):
//!
//! - **filed**: the first call would run after the second and undo it;
//! - **published**: the first call's handler refuses the memo as the second left it, so a run after
//!   the second would end in an error plain Convex never throws;
//! - **answered**: the deployment ran the first call before the update and its answer was lost: it
//!   stands once and is refused nowhere;
//! - **emptied**: the component reset as Bob was away, so his updated device empties its store and
//!   lays the first call again from its outbox (docs/spec/sync/reset.md, Carried);
//! - **signed**: the updated app opens signed out and Bob signs in later.
//!
//! In each, the frame the app sent before its update then arrives, once as the refusal's receipt
//! stands and once as Bob's later writes retired it. And **limited**: with no update, the call's run
//! crosses a Convex limit, which leaves its transaction no room to file that, so the device files
//! the refusal before its caller hears it, and the same frame arriving again as the run would fit
//! runs nothing (docs/spec/storage/outbox.md, Twice).
//!
//! The last cases are the calls the check must let go: Bob's `vaults:padded`, whose `pay` is sealed
//! to a vault that is keyless, so plain, and which names a secret his device does not hold, then
//! his `vaults:shelve`. The deployment runs both, in the order he made them, wherever the first
//! waited (docs/spec/mutations/online.yaml, Unheld, Barrier): **online**; **returned**, made
//! offline; **relaunched**, whose keys no read has answered as the call comes back to its barrier;
//! **cleared**, whose emptied store maps the vault's id to no row until a lookup answers; and
//! **updated**, whose update seals the second call's `pay` to that vault too; and **left**, whose
//! relaunched app opens signed out, the call waiting for its account's next session. And
//! **unopened**: the relaunched device's key slot fails, so no answer can come and the first call
//! is refused, never sent, and the second goes on.
//!
//! Then each read of the store the barrier takes fails once, where the first call waited
//! **online**, **returned**, **relaunched** or **resent**, its answer lost before a relaunch: both
//! calls still run once, in order, and no caller is told his failed. Failed twice, the read ends the
//! store, and the next core over it runs both (docs/spec/storage/end.md, Failed;
//! docs/spec/mutations/online.yaml, Barrier).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::parked::{booted, drive, text};
use super::{World, object, token};
use crate::scale::scratch;

const SHELVE: &str = "vaults:shelve";
const PADDED: &str = "vaults:padded";
const RUN: &str = "resealed";
const FIRST: &str = "first";
const LAST: &str = "last";
const REJECTED: &str = "EMBEDDED_REJECTED";
const INADMISSIBLE: &str = "EMBEDDED_INADMISSIBLE";
/// The reads the barrier takes of its store.
const READS: [&str; 4] = ["low", "unshown", "plain", "mapped"];
/// A name only the plain `pay` spells.
const PAID: &str = "salary";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Filed,
    Published,
    Answered,
    Emptied,
    Signed,
}

impl Case {
    const ALL: [Self; 5] = [
        Self::Filed,
        Self::Published,
        Self::Answered,
        Self::Emptied,
        Self::Signed,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Filed => "filed",
            Self::Published => "published",
            Self::Answered => "answered",
            Self::Emptied => "emptied",
            Self::Signed => "signed",
        }
    }
}

/// What the updated app left of the call.
struct Left {
    /// The forwards it sent holding the text of `pay`.
    forwards: u64,
    /// The frames to the deployment and to Alice's device and the core's traces holding it.
    spilled: u64,
    runs: u64,
    /// The deployment and the devices whose memo stands under another label than Bob's last.
    mislabelled: u64,
    /// The codes of the call's `rejected` revisions.
    refused: Vec<String>,
}

/// The memo's label as device `at` reads it.
fn labelled(world: &mut World, at: usize, (vault, memo): (&Value, &Value)) -> Result<bool, String> {
    let read = world.peer_mut(at)?.driven.next_call();
    let args = object(&[
        ("memo", memo.clone()),
        ("vault", vault.clone()),
        ("read", Value::Float64(f64::from(read))),
    ]);
    Ok(world.loaded(at, CallKind::Query, "vaults:placed", &args)? == Some(text(LAST)))
}

/// The update's declaration: `pay` sealed, as a secret's is.
fn sealing() -> Value {
    let pay = object(&[
        ("audience", text("vault")),
        ("table", text("secrets")),
        ("field", text("pay")),
    ]);
    object(&[("pay", pay)])
}

/// The call's arguments, over a memo of the vault Bob shares with Alice.
struct Shelved {
    vault: Value,
    memo: Value,
    args: Value,
}

fn shelving(world: &mut World, unless: &str, over: &str) -> Result<Shelved, String> {
    let (vault, _) = super::quoted::shared(world, &super::parked::pay())?;
    let beside = super::quoted::unheld(world)?;
    let written = object(&[
        ("vault", vault.clone()),
        ("n", Value::Float64(0.0)),
        ("text", text("memo")),
    ]);
    let memo = world.call(1, CallKind::Mutation, "vaults:memo", &written)?;
    world.settle()?;
    let args = object(&[
        ("memo", memo.clone()),
        ("vault", vault.clone()),
        ("beside", beside),
        ("run", text(RUN)),
        ("label", text(FIRST)),
        ("unless", text(unless)),
        ("over", text(over)),
        ("pay", super::parked::pay()),
    ]);
    Ok(Shelved { vault, memo, args })
}

fn runs(world: &mut World) -> Result<u64, String> {
    let rows = world.socket.rows("reads")?;
    Ok(rows.iter().filter(|row| row["run"] == RUN).count() as u64)
}

/// The frames among `heard` whose `embedded:push` request is of `kind`.
fn asked(heard: &[String], kind: &str) -> Vec<serde_json::Value> {
    let frames = heard
        .iter()
        .filter_map(|frame| serde_json::from_str(frame).ok());
    frames
        .filter(|frame: &serde_json::Value| frame["args"][0]["request"]["kind"] == kind)
        .collect()
}

/// `frame` arrives as its receipt stands, and again once three later writes of Bob's retired it.
fn arrives(world: &mut World, frame: &str, relabelled: &Value) -> Result<(), String> {
    world.socket.read_as(Some(&token("bob")), frame)?;
    for _ in 0..3 {
        world.call(1, CallKind::Mutation, "vaults:relabel", relabelled)?;
    }
    world.socket.read_as(Some(&token("bob")), frame)?;
    world.settle()
}

/// The forward the app sent before its update, as the device's refusal in its place names it.
fn forwarded(refusal: &serde_json::Value, args: &Value) -> Result<String, String> {
    let mut frame = refusal.clone();
    let request = frame["args"][0]["request"]
        .as_object_mut()
        .ok_or("a refusal with no request")?;
    let args: serde_json::Value =
        serde_json::from_str(&storage::json::text(args)).map_err(|error| error.to_string())?;
    request.remove("refusal");
    request.insert("kind".to_owned(), "forward".into());
    request.insert("functionName".to_owned(), SHELVE.into());
    request.insert("crossed".to_owned(), false.into());
    request.insert("args".to_owned(), args);
    Ok(frame.to_string())
}

/// Where a call whose sealed argument a keyless vault leaves plain waited.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kept {
    Online,
    Returned,
    Relaunched,
    Cleared,
    Updated,
    Left,
    Unopened,
    Resent,
}

impl Kept {
    const ALL: [Self; 8] = [
        Self::Online,
        Self::Returned,
        Self::Relaunched,
        Self::Cleared,
        Self::Updated,
        Self::Left,
        Self::Unopened,
        Self::Resent,
    ];
    /// Where a read of the barrier's fails.
    const UNREAD: [Self; 4] = [Self::Online, Self::Returned, Self::Relaunched, Self::Resent];

    const fn name(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Returned => "returned",
            Self::Relaunched => "relaunched",
            Self::Cleared => "cleared",
            Self::Updated => "updated",
            Self::Left => "left",
            Self::Unopened => "unopened",
            Self::Resent => "resent",
        }
    }
}

/// What the two calls over a keyless vault left.
struct Plain {
    /// The first call's writes the deployment holds.
    landed: u64,
    /// The runs of the second.
    runs: u64,
    /// The codes of Bob's `rejected` revisions.
    refused: Vec<String>,
    /// The functions of the forwards the deployment heard, in order, one sent again named once.
    order: Vec<String>,
    /// The callers told their call failed.
    told: u64,
    /// Whether the read that failed ended the store.
    ended: bool,
}

/// One where `answer` tells its caller the call failed.
fn failed(answer: Option<&CoreAnswer>) -> u64 {
    u64::from(matches!(
        answer,
        Some(CoreAnswer::Failed { .. } | CoreAnswer::Threw { .. })
    ))
}

/// The read of the barrier's that fails, and how often.
type Fault = Option<(&'static str, u32)>;

/// Arms `fault`: what is left of the one before it.
fn arm(fault: Fault) -> Fault {
    let mut armed = storage::OWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::replace(&mut *armed, fault)
}

/// `turns` with `fault` armed over them, and Bob's device started again where it ended his store:
/// whether it did.
fn faulted(
    world: &mut World,
    fault: Fault,
    turns: impl FnOnce(&mut World) -> Result<(), String>,
) -> Result<bool, String> {
    arm(fault);
    let ran = turns(world);
    let left = arm(None);
    if left.is_some_and(|(_, failures)| failures > 0) {
        return Err(format!("the barrier never read again: {left:?} left"));
    }
    if fault.is_none_or(|(_, failures)| failures < 2) || ran.is_ok() {
        return ran.map(|()| false);
    }
    let online = world.peer_mut(1)?.online;
    world.restart(1, online, &mut |driven| driven.relaunch_crashed(true))?;
    Ok(true)
}

/// A keyless vault of Bob's, and the arguments of the two calls he makes into it: the row they
/// write, then each call's.
fn keyless(world: &mut World) -> Result<(Value, Value, Value), String> {
    world.call(
        1,
        CallKind::Mutation,
        "vaults:keyless",
        &object(&[("run", text(RUN))]),
    )?;
    world.settle()?;
    let vault = world
        .socket
        .rows("vaults")?
        .iter()
        .find(|row| row["run"] == RUN)
        .and_then(|row| row["_id"].as_str())
        .map(text)
        .ok_or("the deployment holds no keyless vault")?;
    let written = object(&[
        ("vault", vault.clone()),
        ("n", Value::Float64(0.0)),
        ("text", text("memo")),
    ]);
    let memo = world.call(1, CallKind::Mutation, "vaults:memo", &written)?;
    world.settle()?;
    let secret = super::quoted::unheld(world)?;
    let padded = object(&[
        ("secret", secret.clone()),
        ("vault", vault.clone()),
        ("pay", super::parked::pay()),
        ("pad", text("")),
    ]);
    let shelved = object(&[
        ("memo", memo),
        ("vault", vault),
        ("beside", secret.clone()),
        ("run", text(RUN)),
        ("label", text(FIRST)),
        ("unless", text("")),
        ("over", text("")),
        ("pay", super::parked::pay()),
    ]);
    Ok((secret, padded, shelved))
}

/// What becomes of Bob's device between his calls and the network's return.
fn returns(world: &mut World, case: Kept) -> Result<(), String> {
    match case {
        Kept::Online | Kept::Returned | Kept::Relaunched => {}
        Kept::Resent => {
            let withheld = world.late.take().map_or(0, |(_, _, kept)| kept.len());
            if withheld == 0 {
                return Err("the first call's answer was not withheld".to_owned());
            }
            world.network(1, false)?;
        }
        Kept::Cleared => {
            world.socket.rotate()?;
            world.restart_between(1, true, &|_| Ok(()))?;
        }
        Kept::Updated => world.restart_between(1, true, &|path| {
            super::laid::updated(path, SHELVE, Some(sealing())).map(drop)
        })?,
        Kept::Left => {
            world.peer_mut(1)?.token = String::new();
            world.restart_between(1, true, &|_| Ok(()))?;
        }
        Kept::Unopened => {
            world.peer_mut(1)?.keychain = super::Keychain::Refused;
            world.restart_between(1, true, &|_| Ok(()))?;
        }
    }
    Ok(())
}

fn plain(
    pack: &str,
    program: &str,
    dir: &Path,
    (case, fault): (Kept, Fault),
) -> Result<Plain, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let (secret, padded, shelved) = keyless(&mut world)?;
        world.socket.heard = Some(Vec::new());
        match case {
            Kept::Online => {}
            Kept::Resent => world.late = Some((1, "forward", Vec::new())),
            _ => world.network(1, false)?,
        }
        let (made, fault) = match case {
            Kept::Online | Kept::Returned => (fault, None),
            _ => (None, fault),
        };
        let mut calls = Vec::new();
        let mut ended = faulted(&mut world, made, |world| {
            calls.push(drive(world, CallKind::Mutation, PADDED, &padded)?);
            match made {
                Some(_) => world.settle(),
                None => Ok(()),
            }
        })?;
        calls.push(drive(&mut world, CallKind::Mutation, SHELVE, &shelved)?);
        world.settle()?;
        let first = calls
            .first()
            .copied()
            .ok_or("the first call was not made")?;
        let answer = world.peer_mut(1)?.driven.settled(first);
        let mut told = failed(answer.as_ref());
        if !ended && told == 0 && answer.is_some() != (case == Kept::Online) {
            return Err("the first call was answered offline, or never online".to_owned());
        }
        let emptied = world.peer_mut(1)?.emptied.len();
        returns(&mut world, case)?;
        ended |= faulted(&mut world, fault, |world| {
            if matches!(case, Kept::Relaunched | Kept::Resent) {
                world.restart_between(1, false, &|_| Ok(()))?;
            }
            world.network(1, true)?;
            world.settle()
        })?;
        world.settle()?;
        if case == Kept::Left {
            signs_in(&mut world)?;
        }
        if (world.peer_mut(1)?.emptied.len() > emptied) != (case == Kept::Cleared) {
            return Err("the store was emptied where it was not to be, or never was".to_owned());
        }
        let heard = world.socket.heard.take().unwrap_or_default();
        let mut order: Vec<String> = asked(&heard, "forward")
            .iter()
            .filter_map(|frame| frame["args"][0]["request"]["functionName"].as_str())
            .map(str::to_owned)
            .collect();
        let mut named = std::collections::BTreeSet::new();
        order.retain(|path| named.insert(path.clone()));
        for call in calls {
            told += failed(world.peer_mut(1)?.driven.settled(call).as_ref());
        }
        let landed = world.socket.rows("secrets")?;
        let landed = landed
            .iter()
            .filter(|row| row["_id"].as_str() == secret.as_str() && row["n"] == 1.0)
            .count() as u64;
        Ok(Plain {
            landed,
            runs: runs(&mut world)?,
            refused: kept_refused(&mut world)?,
            order,
            told,
            ended,
        })
    })();
    world.socket.close();
    ran
}

/// The gates of [`plain`]: whether each passed.
fn kept(pack: &str, program: &str, dir: &Path, (case, fault): (Kept, Fault)) -> bool {
    let name = &fault.map_or_else(
        || case.name().to_owned(),
        |(read, failures)| format!("{} unread {read} {failures}", case.name()),
    );
    let measured = plain(pack, program, dir, (case, fault));
    std::fs::remove_dir_all(dir).ok();
    let left = match measured {
        Ok(left) => left,
        Err(error) => {
            eprintln!("resealed {name}: {error}");
            return false;
        }
    };
    println!(
        "resealed {name} {}",
        serde_json::json!({ "landed": left.landed, "runs": left.runs, "refused": left.refused, "order": left.order, "told": left.told, "ended": left.ended })
    );
    let sent = case != Kept::Unopened;
    let order: &[&str] = if sent { &[PADDED, SHELVE] } else { &[SHELVE] };
    let misplaced = u64::from(left.order != order);
    let mut passed = true;
    for (gate, unit, count, bound) in [
        (
            "writes landed of a call whose sealed argument a keyless vault leaves plain",
            "writes",
            left.landed,
            u64::from(sent),
        ),
        ("runs of the call made after it", "runs", left.runs, 1),
        (
            "calls over a keyless vault their own device refused",
            "revisions",
            left.refused.len() as u64,
            u64::from(!sent),
        ),
        (
            "orders of the two forwards other than the one their writer made them in",
            "orders",
            misplaced,
            0,
        ),
        (
            "callers told their call over a keyless vault failed",
            "callers",
            left.told,
            0,
        ),
        (
            "stores a read of the barrier's ended",
            "stores",
            u64::from(left.ended),
            u64::from(fault.is_some_and(|(_, failures)| failures > 1)),
        ),
    ] {
        passed &= bench_trace::exact(name, gate, unit, count, bound);
    }
    passed
}

/// Bob signs in on his device, whose app opened signed out.
fn signs_in(world: &mut World) -> Result<(), String> {
    let peer = world.peer_mut(1)?;
    peer.token = token("bob");
    let auth = CoreInput::Auth {
        call: peer.driven.next_call(),
        provider: peer.provider,
        source: true,
        fresh: true,
    };
    peer.driven.drive(vec![auth])?;
    world.settle()
}

/// The codes of Bob's `rejected` revisions.
fn kept_refused(world: &mut World) -> Result<Vec<String>, String> {
    let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
    Ok(called
        .get("page")
        .and_then(Value::as_array)
        .ok_or("vaults:called answered no page")?
        .iter()
        .filter_map(super::oracle::rejected)
        .collect())
}

/// docs/spec/mutations/online.yaml, Unheld; docs/spec/runtime/kernel.yaml, Decided: what Bob's
/// `vaults:padded` leaves, sealed to his keyless vault, whose run patches by id a secret Alice
/// inserted and his device does not hold: the code its caller heard and the forwards it sent.
fn unmet(pack: &str, program: &str, dir: &Path) -> Result<(Option<String>, u64), String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let made = object(&[("run", text(RUN)), ("pay", super::parked::pay())]);
        let secret = world
            .call(0, CallKind::Mutation, "vaults:create", &made)?
            .get("secret")
            .cloned()
            .ok_or("vaults:create answered no secret")?;
        world.settle()?;
        let vault = world.call(
            1,
            CallKind::Mutation,
            "vaults:keyless",
            &object(&[("run", text(RUN))]),
        )?;
        world.settle()?;
        let args = object(&[
            ("secret", secret),
            ("vault", vault),
            ("pay", super::parked::pay()),
            ("pad", text("")),
        ]);
        world.socket.heard = Some(Vec::new());
        let call = drive(&mut world, CallKind::Mutation, PADDED, &args)?;
        world.settle()?;
        let code = heard(&mut world, call)?;
        let sent = world.socket.heard.take().unwrap_or_default();
        Ok((code, asked(&sent, "forward").len() as u64))
    })();
    world.socket.close();
    ran
}

/// The gates of [`unmet`]: whether each passed.
fn unsent(pack: &str, program: &str, dir: &Path) -> bool {
    let measured = unmet(pack, program, dir);
    std::fs::remove_dir_all(dir).ok();
    let (code, forwards) = match measured {
        Ok(left) => left,
        Err(error) => {
            eprintln!("resealed unmet: {error}");
            return false;
        }
    };
    println!(
        "resealed unmet {}",
        serde_json::json!({ "code": code, "forwards": forwards })
    );
    bench_trace::exact(
        "unmet",
        "sealed calls over a row another device inserted not refused EMBEDDED_UNHELD",
        "calls",
        u64::from(code.as_deref() != Some("EMBEDDED_UNHELD")),
        0,
    ) & bench_trace::exact(
        "unmet",
        "forwards of a sealed call over a row another device inserted",
        "forwards",
        forwards,
        0,
    )
}

/// The code device 1's caller heard of `call`.
fn heard(world: &mut World, call: u32) -> Result<Option<String>, String> {
    Ok(match world.peer_mut(1)?.driven.settled(call) {
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => failure
            .data
            .as_ref()
            .and_then(|data| data.get("code"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or(failure.code),
        _ => None,
    })
}

/// What the call past a Convex limit left.
struct Limited {
    /// The code its caller heard.
    code: Option<String>,
    /// The receipts of the call the deployment held as its caller heard it.
    receipts: u64,
    runs: u64,
}

fn limited(pack: &str, program: &str, dir: &Path) -> Result<Limited, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let Shelved { memo, args, .. } = shelving(&mut world, "", "none")?;
        world.socket.heard = Some(Vec::new());
        let call = drive(&mut world, CallKind::Mutation, SHELVE, &args)?;
        world.settle()?;
        let code = heard(&mut world, call)?;
        let sent = super::belated::forwards(&mut world, SHELVE);
        let [(frame, mutation)] = sent.as_slice() else {
            return Err(format!("not one forward went: {sent:?}"));
        };
        let receipts = world.socket.rows("receipts")?;
        let receipts = receipts.iter().filter(|row| row["forwarded"] == *mutation);
        let receipts = receipts.count() as u64;
        let relabelled = object(&[("memo", memo), ("label", text(LAST))]);
        world.call(1, CallKind::Mutation, "vaults:relabel", &relabelled)?;
        arrives(&mut world, frame, &relabelled)?;
        Ok(Limited {
            code,
            receipts,
            runs: runs(&mut world)?,
        })
    })();
    world.socket.close();
    ran
}

fn measured(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Left, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let unless = if case == Case::Published { LAST } else { "" };
        let Shelved { vault, memo, args } = shelving(&mut world, unless, "")?;
        let relabelled = object(&[("memo", memo.clone()), ("label", text(LAST))]);
        if case == Case::Answered {
            world.late = Some((1, "forward", Vec::new()));
        } else {
            world.network(1, false)?;
        }
        let call = drive(&mut world, CallKind::Mutation, SHELVE, &args)?;
        world.settle()?;
        drive(
            &mut world,
            CallKind::Mutation,
            "vaults:relabel",
            &relabelled,
        )?;
        world.settle()?;
        if world.peer_mut(1)?.driven.settled(call).is_some() {
            return Err("the call did not wait".to_owned());
        }
        let withheld = world.late.take().map_or(0, |(_, _, kept)| kept.len());
        let before = runs(&mut world)?;
        if (withheld > 0, before) != (case == Case::Answered, u64::from(case == Case::Answered)) {
            return Err(format!(
                "{withheld} answers withheld, {before} runs before the update"
            ));
        }
        let emptied = world.peer_mut(1)?.emptied.len();
        if case == Case::Emptied {
            world.socket.rotate()?;
        }
        world.socket.heard = Some(Vec::new());
        world.texts.insert(PAID, 0);
        if case == Case::Signed {
            world.peer_mut(1)?.token = String::new();
        }
        world.restart_between(1, true, &|path| {
            super::laid::updated(path, SHELVE, Some(sealing())).map(drop)
        })?;
        world.network(1, true)?;
        world.settle()?;
        if case == Case::Signed {
            signs_in(&mut world)?;
        }
        if (world.peer_mut(1)?.emptied.len() > emptied) != (case == Case::Emptied) {
            return Err("the store was emptied where it was not to be, or never was".to_owned());
        }
        let heard = world.socket.heard.take().unwrap_or_default();
        let holds = |lines: &[String]| lines.iter().filter(|line| line.contains(PAID)).count();
        let forwards = asked(&heard, "forward");
        let forwards = forwards
            .iter()
            .filter(|frame| frame.to_string().contains(PAID))
            .count() as u64;
        let spilled = (holds(&heard) + holds(&world.peer_mut(1)?.traces)) as u64
            + world.texts.get(PAID).copied().unwrap_or_default();
        let refusals = asked(&heard, "refuse");
        if let Some(refusal) = refusals.first() {
            let frame = forwarded(refusal, &args)?;
            arrives(&mut world, &frame, &relabelled)?;
        }
        let refused = kept_refused(&mut world)?;
        let hosted = world
            .socket
            .rows("memos")?
            .iter()
            .any(|row| row["vault"].as_str() == vault.as_str() && row["label"] == LAST);
        let mut mislabelled = u64::from(!hosted);
        for at in [0, 1] {
            mislabelled += u64::from(!labelled(&mut world, at, (&vault, &memo))?);
        }
        Ok(Left {
            forwards,
            spilled,
            runs: runs(&mut world)?,
            mislabelled,
            refused,
        })
    })();
    world.socket.close();
    ran
}

/// The gates of [`limited`]: whether each passed.
fn bounded(pack: &str, program: &str, dir: &Path) -> bool {
    let measured = limited(pack, program, dir);
    std::fs::remove_dir_all(dir).ok();
    let left = match measured {
        Ok(left) => left,
        Err(error) => {
            eprintln!("resealed limited: {error}");
            return false;
        }
    };
    println!(
        "resealed limited {}",
        serde_json::json!({ "code": left.code, "receipts": left.receipts, "runs": left.runs })
    );
    let untyped = u64::from(left.code.as_deref() != Some(INADMISSIBLE));
    let mut passed = true;
    for (gate, unit, count, bound) in [
        (
            "calls past a Convex limit whose caller hears no limitExceeded",
            "calls",
            untyped,
            0,
        ),
        (
            "receipts of a call past a Convex limit as its caller hears it",
            "receipts",
            left.receipts,
            1,
        ),
        (
            "runs of a call past a Convex limit whose frame arrives again",
            "runs",
            left.runs,
            0,
        ),
    ] {
        passed &= bench_trace::exact("limited", gate, unit, count, bound);
    }
    passed
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale resealed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), RUN);
    let mut passed = true;
    for case in Case::ALL {
        let name = case.name();
        let at = dir.join(name);
        let measured = measured(pack, program, &at, case);
        std::fs::remove_dir_all(&at).ok();
        let left = match measured {
            Ok(left) => left,
            Err(error) => {
                eprintln!("resealed {name}: {error}");
                passed = false;
                continue;
            }
        };
        println!(
            "resealed {name} {}",
            serde_json::json!({ "forwards": left.forwards, "spilled": left.spilled, "runs": left.runs, "mislabelled": left.mislabelled, "refused": left.refused })
        );
        let ran = u64::from(case == Case::Answered);
        let kept = left.refused.iter();
        let kept = kept.filter(|code| case == Case::Answered || *code == REJECTED);
        for (gate, unit, count, bound) in [
            (
                "forwards carrying in plain an argument the update seals",
                "forwards",
                left.forwards,
                0,
            ),
            (
                "frames and traces holding in plain an argument the update seals",
                "places",
                left.spilled,
                0,
            ),
            ("runs of the call", "runs", left.runs, ran),
            (
                "places where a label its writer gave the memo first stands over the last",
                "places",
                left.mislabelled,
                0,
            ),
            (
                "rejected revisions keeping the device's refusal of the call",
                "revisions",
                kept.count() as u64,
                1 - ran,
            ),
        ] {
            passed &= bench_trace::exact(name, gate, unit, count, bound);
        }
    }
    passed &= bounded(pack, program, &dir.join("limited"));
    passed &= unsent(pack, program, &dir.join("unmet"));
    for case in Kept::ALL {
        passed &= kept(pack, program, &dir.join(case.name()), (case, None));
    }
    for case in Kept::UNREAD {
        for read in READS {
            // These two are taken as a relaunched core boots: ended there, it leaves the harness no
            // device to start again.
            let boots = matches!(case, Kept::Relaunched | Kept::Resent)
                && matches!(read, "low" | "unshown");
            for failures in 1..=if boots { 1 } else { 2 } {
                let at = dir.join(format!("{}-{read}-{failures}", case.name()));
                passed &= kept(pack, program, &at, (case, Some((read, failures))));
            }
        }
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
