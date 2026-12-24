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
//!
//! And **unmet**: a call of Bob's whose run throws for it finds no vault Alice made, his device
//! lacking it. The deployment runs it once where its `pay` is sealed to a keyless vault, made
//! online or **offline**, or as his keys are **loading**. Its throw is his device's answer where
//! that vault is **keyed**, or a second one its arguments name is, as in **mixed**. Offline it is
//! refused `EMBEDDED_UNHELD` where his device cannot tell whether the vault is keyless, his store
//! **cleared** and filled again or a new one, as in **unknown** (docs/spec/runtime/kernel.yaml,
//! Decided; docs/spec/fields/sealed.yaml, Unkeyed). The read by which his device asks that failing,
//! **unread**, refuses a call just made; it keeps one already waiting, **reread**, and failing
//! twice, **ended**, ends the store (docs/spec/storage/end.md, Failed). The next core over it runs
//! the call once, as it does where his app was **relaunched** while the call waited
//! (docs/spec/storage/outbox.md, Parked).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::parked::{booted, drive, text};
use super::{World, object, request, token};
use crate::scale::scratch;

const SHELVE: &str = "vaults:shelve";
const PADDED: &str = "vaults:padded";
const RAISE: &str = "vaults:raise";
const RUN: &str = "resealed";
/// The run of the vault [`super::quoted::unheld`] has Alice make.
const UNHELD: &str = "unheld0";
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

/// How Bob makes the call whose run throws for a vault his device does not hold.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unmet {
    Online,
    Offline,
    /// Sealed to a keyed vault of his.
    Keyed,
    /// One argument sealed to a keyless vault of his, the next to a keyed one.
    Mixed,
    /// As the deployment's answer to his device's read of its keys is late.
    Unlanded,
    /// Offline, his store emptied and filled again, its key of the vault not yet asked.
    Cleared,
    /// Offline over a new store, which holds no key of the vault.
    Unknown,
    /// The device's read of whether the vault is keyless failing.
    Unread,
    /// As `Unlanded`, that read failing once.
    Reread,
    /// As `Unlanded`, that read failing twice.
    Ended,
    /// As `Unlanded`, his app started again before that answer.
    Relaunched,
}

impl Unmet {
    const ALL: [Self; 11] = [
        Self::Online,
        Self::Offline,
        Self::Keyed,
        Self::Mixed,
        Self::Unlanded,
        Self::Cleared,
        Self::Unknown,
        Self::Unread,
        Self::Reread,
        Self::Ended,
        Self::Relaunched,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Online => "unmet",
            Self::Offline => "unmet offline",
            Self::Keyed => "unmet keyed",
            Self::Mixed => "unmet mixed",
            Self::Unlanded => "unmet loading",
            Self::Cleared => "unmet cleared",
            Self::Unknown => "unmet unknown",
            Self::Unread => "unmet unread",
            Self::Reread => "unmet reread",
            Self::Ended => "unmet ended",
            Self::Relaunched => "unmet relaunched",
        }
    }

    const fn late(self) -> bool {
        matches!(
            self,
            Self::Unlanded | Self::Reread | Self::Ended | Self::Relaunched
        )
    }

    const fn fault(self) -> Fault {
        match self {
            Self::Unread | Self::Reread => Some(("handed", 1)),
            Self::Ended => Some(("handed", 2)),
            _ => None,
        }
    }

    /// The code its caller hears, where his device answers the call.
    const fn code(self) -> Option<&'static str> {
        match self {
            Self::Keyed | Self::Mixed => Some("NO_VAULT"),
            Self::Cleared | Self::Unknown => Some("EMBEDDED_UNHELD"),
            Self::Unread => Some("EMBEDDED_STORAGE"),
            _ => None,
        }
    }
}

/// What [`unmet`] leaves.
struct Met {
    /// The code its caller heard, if it was refused.
    code: Option<String>,
    answered: bool,
    /// The forwards of it sent before the late answer landed.
    early: u64,
    forwards: u64,
    /// The writes of it the deployment holds.
    landed: u64,
    /// The codes of the `rejected` revisions his device keeps.
    kept: Vec<String>,
    /// Whether the core that took the call ended before it was answered.
    ended: bool,
}

/// A vault of Bob's whose `pay` is sealed.
fn keyed(world: &mut World) -> Result<Value, String> {
    let made = object(&[("run", text(RUN)), ("pay", super::parked::pay())]);
    let vault = world
        .call(1, CallKind::Mutation, "vaults:create", &made)?
        .get("vault")
        .cloned()
        .ok_or("vaults:create answered no vault")?;
    world.settle()?;
    Ok(vault)
}

/// The store at `path` removed with the files beside it that are its own.
fn unmade(path: &Path) -> Result<(), String> {
    let name = path.file_name().ok_or("a store of no name")?;
    let name = name.to_string_lossy();
    let beside = path.parent().ok_or("a store in no directory")?;
    for file in std::fs::read_dir(beside).map_err(|error| error.to_string())? {
        let file = file.map_err(|error| error.to_string())?;
        if file.file_name().to_string_lossy().starts_with(&*name) {
            std::fs::remove_file(file.path()).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// docs/spec/mutations/online.yaml, Unheld; docs/spec/runtime/kernel.yaml, Decided: what Bob's
/// call leaves, sealed to vaults of his, whose run throws for it finds no vault Alice inserted, which
/// his device does not hold.
fn unmet(pack: &str, program: &str, dir: &Path, case: Unmet) -> Result<Met, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let (_, args, _) = keyless(&mut world)?;
        let open = args.get("vault").cloned().ok_or("no keyless vault")?;
        let (vault, other) = match case {
            Unmet::Keyed => {
                let vault = keyed(&mut world)?;
                (vault.clone(), vault)
            }
            Unmet::Mixed => (open, keyed(&mut world)?),
            _ => (open.clone(), open),
        };
        let args = object(&[
            ("run", text(UNHELD)),
            ("vault", vault),
            ("pay", super::parked::pay()),
            ("other", other),
            ("rest", super::parked::pay()),
        ]);
        if case == Unmet::Cleared {
            world.network(1, false)?;
            world.socket.rotate()?;
            world.restart_between(1, true, &|_| Ok(()))?;
        }
        if case == Unmet::Unknown {
            world.network(1, false)?;
            world.restart_between(1, false, &unmade)?;
        }
        if matches!(case, Unmet::Offline | Unmet::Cleared) {
            world.network(1, false)?;
        }
        if case.late() {
            world.peer_mut(1)?.online = true;
            world.peer_mut(1)?.driven.drive(vec![
                CoreInput::Network { online: false },
                CoreInput::Network { online: true },
            ])?;
            world.late = Some((1, "query", Vec::new()));
            while world.serve(1)? {}
        }
        world.socket.heard = Some(Vec::new());
        let mut call = 0;
        let fresh = if case.late() { None } else { case.fault() };
        faulted(&mut world, fresh, |world| {
            let peer = world.peer_mut(1)?;
            let stand = Stand::Provider {
                provider: peer.provider,
            };
            call = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Call {
                call,
                request: CallRequest {
                    stand,
                    ..request(CallKind::Mutation, RAISE, &args)
                },
            }])
        })?;
        let mut early = 0;
        if case.late() {
            while world.serve(1)? {}
            early = asked(world.socket.heard.as_deref().unwrap_or_default(), "forward").len();
            let kept = world.late.take().map_or_else(Vec::new, |(.., kept)| kept);
            if kept.is_empty() {
                return Err("the deployment's answer was not late".to_owned());
            }
            if world.peer_mut(1)?.driven.settled(call).is_some() {
                return Err("the call did not wait for its keys".to_owned());
            }
            if case == Unmet::Relaunched {
                world.restart_between(1, true, &|_| Ok(()))?;
                return left(&mut world, (call, early as u64), true);
            }
            let ended = faulted(&mut world, case.fault(), |world| {
                world.peer_mut(1)?.driven.drive(kept)?;
                world.settle()
            })?;
            if ended {
                world.settle()?;
                return left(&mut world, (call, early as u64), true);
            }
        }
        world.settle()?;
        if matches!(case, Unmet::Offline | Unmet::Cleared | Unmet::Unknown) {
            if case.code().is_none()
                && let Some(answer) = world.peer_mut(1)?.driven.settled(call)
            {
                return Err(format!(
                    "the call was answered offline: {:?}",
                    heard(Some(answer))
                ));
            }
            world.network(1, true)?;
            world.settle()?;
        }
        left(&mut world, (call, early as u64), false)
    })();
    world.socket.close();
    ran
}

fn left(world: &mut World, (call, early): (u32, u64), ended: bool) -> Result<Met, String> {
    let answer = world.peer_mut(1)?.driven.settled(call);
    let sent = world.socket.heard.take().unwrap_or_default();
    Ok(Met {
        answered: answer.is_some(),
        code: heard(answer),
        early,
        forwards: asked(&sent, "forward").len() as u64,
        landed: world
            .socket
            .rows("secrets")?
            .iter()
            .filter(|row| row["n"] == 1.0)
            .count() as u64,
        kept: kept_refused(world)?,
        ended,
    })
}

/// The gates of [`unmet`]: whether each passed.
fn sent(pack: &str, program: &str, dir: &Path, case: Unmet) -> bool {
    let name = case.name();
    let measured = unmet(pack, program, dir, case);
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
        serde_json::json!({ "code": left.code, "answered": left.answered, "early": left.early, "forwards": left.forwards, "landed": left.landed, "kept": left.kept, "ended": left.ended })
    );
    let runs = u64::from(case.code().is_none());
    let mut passed = true;
    for (gate, unit, count, bound) in [
        (
            "sealed calls over a row another device inserted whose caller hears another outcome",
            "calls",
            u64::from(
                left.answered == left.ended
                    || left.ended != matches!(case, Unmet::Ended | Unmet::Relaunched)
                    || left.code.as_deref() != case.code(),
            ),
            0,
        ),
        (
            "forwards of a sealed call over a row another device inserted sent before its keys answered",
            "forwards",
            left.early,
            0,
        ),
        (
            "forwards of a sealed call over a row another device inserted",
            "forwards",
            left.forwards,
            runs,
        ),
        (
            "writes of a sealed call over a row another device inserted",
            "writes",
            left.landed,
            runs,
        ),
    ] {
        passed &= bench_trace::exact(name, gate, unit, count, bound);
    }
    passed
}

/// The code `answer` gives its caller.
fn heard(answer: Option<CoreAnswer>) -> Option<String> {
    match answer {
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => failure
            .data
            .as_ref()
            .and_then(|data| data.get("code"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or(failure.code),
        _ => None,
    }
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
        let code = heard(world.peer_mut(1)?.driven.settled(call));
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
    for case in Unmet::ALL {
        passed &= sent(pack, program, &dir.join(case.name()), case);
    }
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
