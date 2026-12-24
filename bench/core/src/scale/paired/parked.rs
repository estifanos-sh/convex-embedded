//! `parked <pack> <socket> [dir]`: a device action's replicated `runMutation` that waits on keys
//! the device has not loaded, over the bench application's deployment in process as `paired.rs`
//! plays it. Bob seats himself in a sealed vault and stashes a secret in it; his network drops and
//! returns, and before his keys answer again his device action `local/spreads:repay` sets the
//! secret's pay, a sealed argument: its `vaults:repay` waits (docs/spec/fields/sealed.yaml,
//! Unkeyed; docs/spec/runtime/kernel.yaml, Awaited, Loaded). He then calls `spreads:seed`, a write
//! made after it. His device pushes the pay before the later write, as it called them, once, under
//! the mutation id its wait was laid under: a crash while it waits keeps it, and a relaunch after it
//! landed pushes it no second time (docs/spec/storage/outbox.md, Parked). Where the deployment
//! refuses it after its action ended across a crash, Bob's device keeps it as a `rejected` revision
//! of the secret (docs/spec/mutations/revisions.yaml, Called; Principle 5). Where his device
//! closes while the pay waits, its store holds the pay sealed, never its plaintext; and where he
//! calls `vaults:repay` as a provider whose sign-in never answered, so the call waits for its
//! admission in no account whose keys his device holds, its store holds a stand-in of the pay
//! (docs/spec/fields/sealed.yaml, Unkeyed, Laid; docs/spec/storage/outbox.md, Parked;
//! docs/spec/runtime/kernel.yaml, Gated). Where his admitted call of `vaults:repay` waits on his
//! keys and Carol's token replaces his provider's before he relaunches, the call runs as no one
//! but Bob: it waits while Carol stands and runs once his own token stands again
//! (docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked). Where `n` writes he
//! calls as his provider wait behind the pay and a second provider's token names him too, that
//! token visits none of them, at `n` and `10n` alike (docs/spec/runtime/kernel.yaml, Gated, Loaded).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Stand};
use value::{Hex, Value};

use super::{Driven, Hears, Peer, World, again, object, request, token};

const RUN: &str = "parked";
const LATER: &str = "parked-later";
const REPAID: &str = "vaults:repay";
/// The sealed write the [`withheld`] rows make, naming its audience alone.
const STOCKED: &str = "vaults:stock";
/// The replicated write the guessed and refused rows make.
const FLAG: &str = "notes:flag";

pub(super) const SALARY: f64 = 918_273.0;

/// How the run ends while the pay waits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Close {
    /// Bob's device relaunches cleanly once the pay landed.
    Kept,
    /// Bob's device crashes while the pay waits.
    Crashed,
    /// The deployment flagged the run, so it refuses the pay, and Bob's device crashes while it
    /// waits.
    Refused,
    /// Bob's store is found corrupt while the pay waits, and reopens.
    Corrupted,
    /// Bob's store's next durable sync fails while the pay waits, and it reopens.
    Unsynced,
    /// Bob's device closes cleanly while the pay waits, and relaunches.
    Closed,
    /// Bob calls `vaults:repay` itself as a provider whose sign-in never answered, and his
    /// device closes cleanly while it waits for that admission.
    Gated,
}

impl Close {
    const fn name(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::Crashed => "crashed",
            Self::Refused => "refused",
            Self::Corrupted => "corrupted",
            Self::Unsynced => "unsynced",
            Self::Closed => "closed",
            Self::Gated => "gated",
        }
    }
}

/// What [`replaced`] found of Bob's waiting pay.
#[derive(Default)]
pub(super) struct Replaced {
    /// The pays pushed, and the call revisions of `vaults:repay` kept, while Carol's token stood
    /// on his provider.
    pub(super) foreign: usize,
    /// The pays pushed once his own token stood on it again.
    pub(super) returned: usize,
}

/// What Bob's device pushed, and what it kept of the secret.
#[derive(Default)]
struct Pushed {
    /// The functions of the records his pushes carried, in the order they were sent.
    order: Vec<String>,
    /// The mutation ids the pay's records were pushed under.
    ids: Vec<String>,
    /// The codes of the secret's `rejected` revisions his device holds.
    rejected: Vec<String>,
    /// Whether the action's caller heard its answer once the world was quiet.
    answered: bool,
    /// The calls Bob's closed store held the pay's salary in as plaintext.
    plain: usize,
}

pub(super) fn drive(
    world: &mut World,
    kind: CallKind,
    name: &str,
    args: &Value,
) -> Result<u32, String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: request(kind, name, args),
    }])?;
    Ok(call)
}

pub(super) fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// The functions Bob's pushes carried in order, and the mutation ids the pay was pushed under.
pub(super) fn pushes(world: &mut World) -> (Vec<String>, Vec<String>) {
    let (mut order, mut ids) = (Vec::new(), Vec::new());
    for frame in world
        .socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
    {
        let record = &frame["args"][0]["request"]["record"];
        let Some(function) = record["n"].as_str() else {
            continue;
        };
        if function == REPAID {
            ids.push(record["s"].as_str().unwrap_or_default().to_owned());
        }
        if order.last().is_none_or(|last| last != function) {
            order.push(function.to_owned());
        }
    }
    (order, ids)
}

fn holds_salary(value: &Value) -> bool {
    match value {
        Value::Float64(number) => (*number - SALARY).abs() < f64::EPSILON,
        Value::Array(items) => items.iter().any(holds_salary),
        Value::Object(object) => object.iter().any(|(_, value)| holds_salary(value)),
        _ => false,
    }
}

/// The calls the closed store at `path` holds in its outbox, under the partition its core stood
/// in, `standing`, whose arguments hold the pay's salary as plaintext.
pub(super) fn plaintext(path: &Path, standing: &str) -> Result<usize, String> {
    let store = storage::EmbeddedStore::open(
        &path.to_string_lossy(),
        "",
        standing,
        super::super::device::entropy(),
        crate::KEY,
        super::super::device::now(1),
    )
    .map_err(|error| error.to_string())?;
    let requeued = store
        .outbox()
        .carry(&[], &[])
        .map_err(|error| error.to_string())?;
    let plain = requeued
        .replays
        .iter()
        .chain(requeued.waiting.iter().map(|(carried, ..)| carried))
        .chain(requeued.loading.iter().map(|(carried, _)| carried))
        .filter(|carried| holds_salary(&carried.args))
        .count();
    store.close().map_err(|error| error.to_string())?;
    Ok(plain)
}

/// Bob's device ended as `close` says while the pay waits, and the world settled: whether the
/// action's caller heard its answer before any relaunch took the host's calls away, and the calls
/// his closed store held the salary in as plaintext.
fn closed(world: &mut World, close: Close, action: u32) -> Result<(bool, usize), String> {
    let heard = |world: &mut World| -> Result<bool, String> {
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        Ok(peer.driven.settled(action).is_some())
    };
    let mut plain = 0;
    let answered = match close {
        Close::Corrupted | Close::Unsynced => {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            if close == Close::Corrupted {
                peer.driven.corrupted();
            } else {
                peer.driven.unsynced();
            }
            peer.driven.drive(Vec::new())?;
            if !peer.driven.ended {
                world.settle()?;
            }
            let answered = heard(world)?;
            if world.peers.get(1).is_some_and(|peer| peer.driven.ended) {
                world.restart_between(1, true, &|_| Ok(()))?;
            }
            answered
        }
        Close::Crashed | Close::Refused => {
            world.relaunched(1, true, &mut |driven| driven.relaunch_crashed(true))?;
            false
        }
        Close::Kept => {
            world.settle()?;
            let answered = heard(world)?;
            world.restart_between(1, true, &|_| Ok(()))?;
            answered
        }
        Close::Closed | Close::Gated => {
            let standing = world.peers.get(1).ok_or("no bob")?.driven.core.standing();
            let held = std::cell::Cell::new(0);
            world.restart_between(1, true, &|path| {
                held.set(plaintext(path, &standing)?);
                Ok(())
            })?;
            plain = held.get();
            false
        }
    };
    world.settle()?;
    Ok((answered, plain))
}

/// Bob's `vaults:repay` made as his admitted provider while it waits on his keys, which the
/// deployment answers late: the provider's source is installed again with Carol's token, which his
/// host answers before the deployment hears anything, his device relaunches while the pay waits
/// and the world quiets, and then his own token is installed again. What ran as Carol, the call
/// revisions her partition keeps and the pays pushed while she stood, and the pays pushed once Bob
/// was back with `back`, his own token or a later sign-in's (docs/spec/runtime/kernel.yaml, Gated).
/// `between` reads Bob's closed store at his relaunch, given the partition it stood in.
pub(super) fn replaced(
    world: &mut World,
    args: &Value,
    back: &str,
    between: &dyn Fn(&Path, &str) -> Result<(), String>,
) -> Result<Replaced, String> {
    world.late = Some((1, "query", Vec::new()));
    while world.serve(1)? {}
    world.late = None;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let provider = peer.provider;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand: Stand::Provider { provider },
            ..request(CallKind::Mutation, REPAID, args)
        },
    }])?;
    let resource = |world: &mut World, held: String| -> Result<(), String> {
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        peer.token = held;
        let auth = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Auth {
            call: auth,
            provider,
            source: true,
            fresh: true,
        }])
    };
    resource(world, token("carol"))?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let heard = peer
        .driven
        .heard
        .as_mut()
        .map_or_else(Vec::new, std::mem::take);
    let mut answers = Vec::new();
    for effect in heard {
        match effect {
            binding::CoreEffect::Auth { op, provider, .. } => {
                answers.push(peer.answer(op, provider, None));
            }
            effect => peer.driven.heard.get_or_insert_default().push(effect),
        }
    }
    peer.driven.drive(answers)?;
    let standing = peer.driven.core.standing();
    world.restart_between(1, true, &|path| between(path, &standing))?;
    world.settle()?;
    let (_, carol) = pushes(world);
    let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
    let revisions = called
        .get("page")
        .and_then(Value::as_array)
        .map_or(0, |page| {
            page.iter()
                .filter(|revision| revision.get("path").and_then(Value::as_str) == Some(REPAID))
                .count()
        });
    world.socket.heard = Some(Vec::new());
    resource(world, back.to_owned())?;
    world.settle()?;
    Ok(Replaced {
        foreign: carol.len() + revisions,
        returned: pushes(world).1.len(),
    })
}

/// Bob's `salary` of the pay, as the calls `owner` writes it.
pub(super) fn pay() -> Value {
    object(&[("owner", text("bob")), ("salary", Value::Float64(SALARY))])
}

/// How the host answers a gated call's provider: as its own source does, as a second tab signed
/// in to an account does, or never.
pub(super) enum Tab<'a> {
    Host,
    Signed(&'a str),
    Unsigned,
}

/// Device `at`'s call of `name` with `args`, made as a provider whose sign-in its host has not answered,
/// so it waits for that admission; its host answers it with `tab`'s token where named, as a
/// second tab signed in to another account does: its call.
pub(super) fn gated(
    world: &mut World,
    (at, tab): (usize, Tab<'_>),
    name: &str,
    args: &Value,
) -> Result<u32, String> {
    let peer = world.peers.get_mut(at).ok_or("no device")?;
    let arrive = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: true,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = peer.driven.settled(arrive) else {
        return Err("arrive numbered no provider".to_owned());
    };
    match tab {
        Tab::Signed(account) => peer.tab = Some((provider, token(account))),
        Tab::Unsigned => peer.unsigned = Some(provider),
        Tab::Host => {}
    }
    let auth = peer.driven.next_call();
    let call = peer.driven.next_call();
    peer.driven.drive(vec![
        CoreInput::Auth {
            call: auth,
            provider,
            source: true,
            fresh: true,
        },
        CoreInput::Call {
            call,
            request: CallRequest {
                stand: Stand::Provider { provider },
                ..request(CallKind::Mutation, name, args)
            },
        },
    ])?;
    Ok(call)
}

/// The bench deployment in process with Alice's and Bob's devices booted and settled.
pub(super) fn booted(pack: &str, program: &str, dir: &Path) -> Result<World, String> {
    let mut world = World::open(program)?;
    for (user, name) in [(1, "alice"), (2, "bob")] {
        let mut peer = Peer::new(name, user, Driven::apart(pack, &dir.join(name))?);
        peer.token = token(name);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    Ok(world)
}

/// Bob's sealed vault and its secret, made and settled, his network dropped and back since, so his
/// keys answer again only once the deployment does: the vault and the secret.
pub(super) fn seated(world: &mut World) -> Result<(Value, Value), String> {
    let created = world.call(
        1,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", text(RUN)),
            (
                "pay",
                object(&[("owner", text("bob")), ("salary", Value::Float64(1.0))]),
            ),
        ]),
    )?;
    let field = |name: &str| {
        created
            .get(name)
            .cloned()
            .ok_or_else(|| format!("vaults:create answered no {name}"))
    };
    let seated = (field("vault")?, field("secret")?);
    world.settle()?;
    world.socket.heard = Some(Vec::new());
    world.peers.get_mut(1).ok_or("no bob")?.driven.drive(vec![
        CoreInput::Network { online: false },
        CoreInput::Network { online: true },
    ])?;
    Ok(seated)
}

/// The run of [`replaced`] in a world of its own at `dir`, Bob back with `back`, which it removes
/// after; a run that failed counts as one that ran as Carol.
fn swapped(pack: &str, program: &str, dir: &Path, back: &str) -> Replaced {
    let ran = (|| -> Result<Replaced, String> {
        let mut world = booted(pack, program, dir)?;
        let ran = seated(&mut world).and_then(|(vault, secret)| {
            replaced(
                &mut world,
                &object(&[
                    ("secret", secret),
                    ("vault", vault),
                    ("run", text(RUN)),
                    ("pay", pay()),
                ]),
                back,
                &|_, _| Ok(()),
            )
        });
        world.socket.close();
        ran
    })();
    std::fs::remove_dir_all(dir).ok();
    ran.unwrap_or_else(|error| {
        eprintln!("parked: {error}");
        Replaced {
            foreign: usize::MAX,
            returned: 0,
        }
    })
}

/// Bob's own provider's call, laid while Alice's tab on his device holds the session, and the
/// providers of both (docs/spec/runtime/kernel.yaml, Admitted).
fn tabbed(world: &mut World) -> Result<(u32, u32, u32), String> {
    let flag = object(&[("run", text(RUN))]);
    let tab = gated(world, (1, Tab::Signed("alice")), "notes:flag", &flag)?;
    world.settle()?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let (alice, _) = peer.tab.clone().ok_or("no alice tab")?;
    let own = peer.provider;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand: Stand::Provider { provider: own },
            ..request(CallKind::Mutation, "notes:flag", &flag)
        },
    }])?;
    world.settle()?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    if peer.driven.settled(tab).is_none() {
        return Err("alice's tab call never answered".to_owned());
    }
    if peer.driven.settled(call).is_some() {
        return Err("bob's call answered while alice's tab held the session".to_owned());
    }
    Ok((own, alice, call))
}

/// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/status.yaml, Paused
fn awaiting(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let (own, alice, call) = tabbed(&mut world)?;
        let mut faults = Vec::new();
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        if peer.driven.accounts.get(&own) != Some(&true) {
            faults.push(format!(
                "bob's provider {own} waits while alice's tab holds the session, and its client was not told paused account"
            ));
        }
        peer.driven.drive(vec![CoreInput::Visibility {
            provider: alice,
            visible: false,
        }])?;
        world.settle()?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        if peer.driven.accounts.get(&own) == Some(&true) {
            faults.push("bob's client still reads paused account once alice's tab hid".to_owned());
        }
        if !matches!(peer.driven.settled(call), Some(CoreAnswer::Returned { .. })) {
            faults.push(format!(
                "bob's call did not return once alice's tab hid: {:?}",
                peer.driven.settled(call)
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// A client's source handed to the core that replaced the one it waited under, as a worker's
/// reconnect or a runner's relaunch hands it, reads where that core's wait stands: no tab holds
/// the fresh core's session, so its client no longer reads paused account
/// (docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/status.yaml, Paused).
fn reinstalled(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let (own, ..) = tabbed(&mut world)?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let waited = peer.driven.accounts.get(&own).copied();
        world.restart_between(1, true, &|_| Ok(()))?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let reads = peer.driven.accounts.get(&peer.provider).copied().or(waited);
        Ok(if reads == Some(true) {
            vec!["bob's client, its source handed to a fresh core no tab holds, still reads paused account".to_owned()]
        } else {
            Vec::new()
        })
    })();
    world.socket.close();
    ran
}

fn measured(pack: &str, program: &str, dir: &Path, close: Close) -> Result<Pushed, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Pushed, String> {
        if close == Close::Refused {
            world.call(
                0,
                CallKind::Mutation,
                "notes:flag",
                &object(&[("run", text(RUN))]),
            )?;
        }
        let (vault, secret) = seated(&mut world)?;
        if close == Close::Gated {
            let args = object(&[
                ("secret", secret),
                ("vault", vault),
                ("run", text(RUN)),
                ("pay", pay()),
            ]);
            let call = gated(&mut world, (1, Tab::Host), REPAID, &args)?;
            let (_, plain) = closed(&mut world, close, call)?;
            return Ok(Pushed {
                order: Vec::new(),
                ids: Vec::new(),
                rejected: Vec::new(),
                answered: false,
                plain,
            });
        }
        let action = drive(
            &mut world,
            CallKind::Action,
            "local/spreads:repay",
            &object(&[
                ("secret", secret.clone()),
                ("vault", vault),
                ("run", text(RUN)),
                ("salary", Value::Float64(SALARY)),
            ]),
        )?;
        drive(
            &mut world,
            CallKind::Mutation,
            "spreads:seed",
            &object(&[("run", text(LATER)), ("n", Value::Float64(1.0))]),
        )?;
        let (answered, plain) = closed(&mut world, close, action)?;
        let (order, ids) = pushes(&mut world);
        let history = world.call(
            1,
            CallKind::Query,
            "vaults:history",
            &object(&[("secret", secret)]),
        )?;
        let rejected = history
            .get("page")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |page| {
                page.iter().filter_map(super::oracle::rejected).collect()
            });
        Ok(Pushed {
            order,
            ids,
            rejected,
            answered,
            plain,
        })
    })();
    world.socket.close();
    ran
}

/// Each gate of the row: its name, its count and its bound.
fn passes(
    [kept, crashed, refused, corrupted, unsynced, closed, gated]: [&Pushed; 7],
    replaced: &Replaced,
) -> [(&'static str, u64, u64); 8] {
    let overtaken = |pushed: &Pushed| {
        let waited = pushed.order.iter().position(|function| function == REPAID);
        let later = pushed
            .order
            .iter()
            .position(|function| function == "spreads:seed");
        waited.is_none_or(|waited| later.is_some_and(|later| later < waited))
    };
    [
        (
            "an action's waiting write pushed after a write its device called later",
            u64::from(overtaken(kept)) + u64::from(overtaken(crashed)),
            0,
        ),
        (
            "an action's waiting write pushed after its device crashed",
            crashed.ids.len() as u64,
            1,
        ),
        (
            "pushes of an action's waiting write, its device relaunched after",
            kept.ids.len() as u64,
            1,
        ),
        (
            "rejected revisions of a waiting write refused after its action ended",
            refused.rejected.len() as u64,
            1,
        ),
        (
            "waiting writes whose closed store held a sealed argument as plaintext",
            (closed.plain + gated.plain) as u64,
            0,
        ),
        (
            "admitted waiting writes run as the account whose token replaced their provider's",
            replaced.foreign as u64,
            0,
        ),
        (
            "admitted waiting writes pushed once their account's token stood again",
            replaced.returned as u64,
            1,
        ),
        (
            "actions waiting on a write unanswered once a reopen quieted",
            u64::from(!corrupted.answered) + u64::from(!unsynced.answered),
            0,
        ),
    ]
}

/// As `kept`, with `total` writes Bob then calls as his provider, waiting behind the pay; then a
/// second provider arrives and its token names Bob too: the waiting calls his core visited in
/// that token's turn, while the provider they stand as stays live (docs/spec/runtime/kernel.yaml,
/// Gated, Loaded).
fn accounted(pack: &str, program: &str, dir: &Path, total: u32) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let created = world.call(
            1,
            CallKind::Mutation,
            "vaults:create",
            &object(&[("run", text(RUN)), ("pay", pay())]),
        )?;
        let field = |name: &str| {
            created
                .get(name)
                .cloned()
                .ok_or_else(|| format!("vaults:create answered no {name}"))
        };
        let (vault, secret) = (field("vault")?, field("secret")?);
        world.settle()?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        peer.driven.drive(vec![
            CoreInput::Network { online: false },
            CoreInput::Network { online: true },
        ])?;
        drive(
            &mut world,
            CallKind::Action,
            "local/spreads:repay",
            &object(&[
                ("secret", secret),
                ("vault", vault),
                ("run", text(RUN)),
                ("salary", Value::Float64(SALARY)),
            ]),
        )?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let stand = Stand::Provider {
            provider: peer.provider,
        };
        let mut calls = Vec::new();
        for at in 0..total {
            let call = peer.driven.next_call();
            calls.push(CoreInput::Call {
                call,
                request: CallRequest {
                    stand: stand.clone(),
                    ..request(
                        CallKind::Mutation,
                        "spreads:seed",
                        &object(&[("run", text(LATER)), ("n", Value::Float64(f64::from(at)))]),
                    )
                },
            });
        }
        peer.driven.drive(calls)?;
        let arrive = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Arrive {
            call: arrive,
            hosted: true,
        }])?;
        let Some(CoreAnswer::Provider { provider }) = peer.driven.settled(arrive) else {
            return Err("arrive numbered no provider".to_owned());
        };
        peer.driven.heard = Some(Vec::new());
        let auth = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Auth {
            call: auth,
            provider,
            source: true,
            fresh: true,
        }])?;
        let heard = peer.driven.heard.replace(Vec::new()).unwrap_or_default();
        let op = heard
            .into_iter()
            .find_map(|effect| match effect {
                CoreEffect::Auth {
                    op, provider: of, ..
                } if of == provider => Some(op),
                _ => None,
            })
            .ok_or("the second provider's token was never read")?;
        let tokens = vec![peer.answer(op, provider, None)];
        let visits = peer.driven.core.call_visits();
        peer.driven.drive(tokens)?;
        Ok(peer.driven.core.call_visits() - visits)
    })();
    world.socket.close();
    ran
}

/// Bob's device makes `notes:flag` as a provider whose token its host never answers, retires
/// that provider so the call ends `signedOut`, and signs out. The faults: the signed-out Not saved
/// list shows no revision of the call with its path, code and failure and `data.args` null, or the
/// store keeps the revision without its arguments (docs/spec/mutations/revisions.yaml, Called).
fn unread(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let flag = FLAG;
        let call = gated(
            &mut world,
            (1, Tab::Unsigned),
            flag,
            &object(&[("run", text(RUN))]),
        )?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let provider = peer.unsigned.ok_or("no unsigned provider")?;
        let durable = peer
            .driven
            .core
            .durable_of(call)
            .ok_or("the call was laid under no durable id")?
            .to_owned();
        peer.driven.drive(vec![CoreInput::Retire { provider }])?;
        world.settle()?;
        for source in [false, true] {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            peer.token = String::new();
            let auth = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Auth {
                call: auth,
                provider: peer.provider,
                source,
                fresh: true,
            }])?;
            world.settle()?;
        }
        let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
        let listed = called
            .get("page")
            .and_then(Value::as_array)
            .and_then(|page| {
                page.iter().find(|revision| {
                    revision.get("mutationId").and_then(Value::as_str) == Some(durable.as_str())
                })
            });
        let mut faults = Vec::new();
        match listed {
            None => faults.push(format!(
                "the signed-out list shows no revision of {durable}"
            )),
            Some(revision) => {
                let data = revision.get("data");
                let field = |name: &str| data.and_then(|data| data.get(name));
                if revision.get("path").and_then(Value::as_str) != Some(flag)
                    || revision.get("code").and_then(Value::as_str) != Some("EMBEDDED_REJECTED")
                    || !matches!(field("failure"), Some(Value::Object(_)))
                {
                    faults.push(format!(
                        "its revision shows no path, code or failure: {revision:?}"
                    ));
                }
                if field("args") != Some(&Value::Null) {
                    faults.push(format!("its revision shows args {:?}", field("args")));
                }
            }
        }
        let stored = world
            .peers
            .get(1)
            .ok_or("no bob")?
            .driven
            .core
            .called_signed_out(&durable, flag)
            .map_err(|error| error.to_string())?;
        if matches!(stored, None | Some(Value::Null)) {
            faults.push(format!("the store keeps {stored:?} of its arguments"));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// Bob's device, standing in his partition, sets a new source. Where `failed` is false it calls
/// while the source's first read is in flight and the read names Carol: the call is the read's,
/// as Convex's client runs it, so it runs once as Carol and its caller hears its result. Where
/// `failed` is true the read fails, Bob calls after, on the guess of the store's person, and the
/// link's own token then names Carol, which the deployment admits: the guessed call is refused
/// `signedOut` and never pushed (Guessed call binding; docs/spec/runtime/kernel.yaml, Gated).
fn guessed(pack: &str, program: &str, dir: &Path, failed: bool) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let flag = FLAG;
        world.socket.heard = Some(Vec::new());
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let provider = peer.provider;
        peer.token = token("carol");
        let auth = peer.driven.next_call();
        let call = peer.driven.next_call();
        let made = CoreInput::Call {
            call,
            request: CallRequest {
                stand: Stand::Provider { provider },
                ..request(CallKind::Mutation, flag, &object(&[("run", text(RUN))]))
            },
        };
        let set = CoreInput::Auth {
            call: auth,
            provider,
            source: true,
            fresh: true,
        };
        let mut made = Some(made);
        peer.driven.drive(if failed {
            vec![set]
        } else {
            vec![set].into_iter().chain(made.take()).collect()
        })?;
        let heard = peer
            .driven
            .heard
            .as_mut()
            .map_or_else(Vec::new, std::mem::take);
        let mut answers = Vec::new();
        let mut first = true;
        for effect in heard {
            match effect {
                binding::CoreEffect::Auth {
                    op, provider: of, ..
                } if first && of == provider => {
                    first = false;
                    answers.push(if failed {
                        CoreInput::Token {
                            op,
                            token: None,
                            failure: Some(binding::HostFailure {
                                kind: binding::HostFailureKind::Refused,
                                message: "the source cannot reach its issuer".to_owned(),
                            }),
                        }
                    } else {
                        peer.answer(op, provider, None)
                    });
                }
                effect => peer.driven.heard.get_or_insert_default().push(effect),
            }
        }
        if first {
            return Err("the new source asked for no token".to_owned());
        }
        peer.driven
            .drive(answers.into_iter().chain(made).collect())?;
        world.settle()?;
        let pushed = pushed(&mut world, flag);
        let mut faults = Vec::new();
        let answer = world.peers.get_mut(1).ok_or("no bob")?.driven.settled(call);
        let heard = format!("{answer:?}");
        if failed && (pushed != 0 || !heard.contains("signedOut")) {
            faults.push(format!(
                "the call made on Bob's guess was pushed {pushed} times as Carol's, its caller heard {heard}"
            ));
        }
        if !failed && (pushed != 1 || !heard.contains("Returned")) {
            faults.push(format!(
                "the call made during Carol's read was pushed {pushed} times, its caller heard {heard}"
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The pushes of `path` the socket heard since its record of them began, which this begins again.
fn pushed(world: &mut World, path: &str) -> usize {
    world
        .socket
        .heard
        .replace(Vec::new())
        .unwrap_or_default()
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| {
            frame["type"] == "Mutation"
                && frame["udfPath"] == "embedded:push"
                && frame["args"][0]["request"]["record"]["n"] == path
        })
        .count()
}

/// The runs of a record the deployment applied from Bob's device past the first `seen` it applied,
/// which this moves past them: each the module it ran in and who it ran as.
fn ran(world: &mut World, seen: &mut usize) -> Result<Vec<String>, String> {
    let seat = u64::from(world.peers.get(1).ok_or("no bob")?.session);
    let applied = world.socket.applied()?;
    let since = std::mem::replace(seen, applied.len());
    Ok(applied
        .iter()
        .skip(since)
        .filter(|run| run["seat"].as_u64() == Some(seat))
        .filter_map(|run| {
            let (module, _) = run["path"].as_str()?.split_once(':')?;
            Some(format!(
                "{module} as {}",
                run["subject"].as_str().unwrap_or("no one")
            ))
        })
        .collect())
}

/// The token reads Bob's core asked of his own source and its host has not answered, which this
/// takes, every other effect left for the world's next turn.
fn asks(peer: &mut Peer) -> Result<Vec<u32>, String> {
    let heard = peer
        .driven
        .heard
        .as_mut()
        .map_or_else(Vec::new, std::mem::take);
    let mut ops = Vec::new();
    for effect in heard {
        match effect {
            CoreEffect::Auth { op, provider, .. } if provider == peer.provider => ops.push(op),
            effect => peer.driven.heard.get_or_insert_default().push(effect),
        }
    }
    if ops.is_empty() {
        return Err("the source was asked for no token".to_owned());
    }
    Ok(ops)
}

/// The host's answer to token read `op`, whose source cannot reach its issuer.
fn unfetched(op: u32) -> CoreInput<'static> {
    CoreInput::Token {
        op,
        token: None,
        failure: Some(binding::HostFailure {
            kind: binding::HostFailureKind::Network,
            message: "the source cannot reach its issuer".to_owned(),
        }),
    }
}

/// `notes:flag` as Bob's own provider calls it, and its call.
fn flagged(peer: &mut Peer) -> (u32, CoreInput<'static>) {
    let call = peer.driven.next_call();
    let provider = peer.provider;
    let made = CoreInput::Call {
        call,
        request: CallRequest {
            stand: Stand::Provider { provider },
            ..request(CallKind::Mutation, FLAG, &object(&[("run", text(RUN))]))
        },
    };
    (call, made)
}

/// Bob's source set again on his device, handing `held`, and the world settled.
fn sourced(world: &mut World, held: String) -> Result<(), String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    peer.token = held;
    let call = peer.driven.next_call();
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Auth {
        call,
        provider,
        source: true,
        fresh: true,
    }])?;
    world.settle()
}

/// How the link gives up a source whose tokens the deployment refuses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// The forced read after the refusal hands the refused token again.
    Same,
    /// Each forced read hands another refused token, past the link's confirmation attempts.
    Attempts,
    /// The forced read after the refusal hands no token.
    Nobody,
}

impl Refusal {
    /// The tokens the refused source hands its forced reads.
    fn refetched(self) -> VecDeque<String> {
        match self {
            Self::Same => VecDeque::new(),
            Self::Attempts => (1..=3).map(|n| super::lapsed("carol", n)).collect(),
            Self::Nobody => VecDeque::from([String::new()]),
        }
    }
}

/// Bob's device, its store holding Bob, sets a source whose tokens for Carol the deployment refuses
/// as `refusal` says. A call made as the read begins is hers: the link's give-up refuses it
/// `signedOut`, never pushed (Guessed call binding; docs/spec/sync/auth/switch.yaml, Refused;
/// docs/spec/runtime/kernel.yaml, Gated).
fn refused(pack: &str, program: &str, dir: &Path, refusal: Refusal) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        world.socket.heard = Some(Vec::new());
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let provider = peer.provider;
        peer.token = super::lapsed("carol", 0);
        peer.refetched = refusal.refetched();
        let auth = peer.driven.next_call();
        let (call, made) = flagged(peer);
        peer.driven.drive(vec![
            CoreInput::Auth {
                call: auth,
                provider,
                source: true,
                fresh: true,
            },
            made,
        ])?;
        world.settle()?;
        let pushed = pushed(&mut world, FLAG);
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let heard = format!("{:?}", peer.driven.settled(call));
        Ok(if pushed == 0 && heard.contains("signedOut") {
            Vec::new()
        } else {
            vec![format!(
                "the call made as carol was pushed {pushed} times, its caller heard {heard}"
            )]
        })
    })();
    world.socket.close();
    ran
}

/// The faults of how Bob's device keeps the one save refused as `user`'s was given up: the list its
/// store shows signed out, and, where `user` is Bob, the one it shows him once he is back, which
/// reads the save's arguments. No read named an account of another's on this device, so theirs are
/// kept signed out and never read (docs/spec/mutations/revisions.yaml, Called).
fn kept(world: &mut World, user: &str) -> Result<Vec<String>, String> {
    let mut lists = Vec::new();
    for bob in [false, true] {
        if bob {
            sourced(world, token("bob"))?;
        }
        let listed = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
        let refused: Vec<Option<Value>> = listed
            .get("page")
            .and_then(Value::as_array)
            .ok_or("the list answered no page")?
            .iter()
            .filter(|revision| {
                revision.get("path").and_then(Value::as_str) == Some(FLAG)
                    && revision.get("code").and_then(Value::as_str) == Some("EMBEDDED_REJECTED")
            })
            .map(|revision| revision.get("data")?.get("args").cloned())
            .collect();
        lists.push(refused);
    }
    let typed = object(&[("run", text(RUN))]);
    let expected = if user == "bob" {
        [Vec::new(), vec![Some(typed)]]
    } else {
        [vec![Some(Value::Null)], Vec::new()]
    };
    Ok(if lists == expected {
        Vec::new()
    } else {
        vec![format!(
            "the refused save is listed signed out and to Bob as {lists:?}, not {expected:?}"
        )]
    })
}

/// Bob's save beside the link's give-up of `user`, whose tokens the deployment refuses: made
/// before his host hears of it (`crossing`) it was made as `user`, so it is refused `signedOut`,
/// never runs and is [`kept`]; made after, no source set since, it is no one's and runs once signed out, as
/// Convex's client runs it once `tryToReauthenticate` clears its auth. The store no longer holds
/// Bob, given up or not (docs/spec/sync/auth/switch.yaml, Refused; docs/spec/runtime/kernel.yaml,
/// Gated).
fn given(
    pack: &str,
    program: &str,
    dir: &Path,
    (user, crossing): (&str, bool),
) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let mut seen = world.socket.applied()?.len();
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let held = peer.driven.core.standing();
        let (call, made) = flagged(peer);
        let mut made = Some(made);
        if crossing && let Some(made) = made.take() {
            peer.hears = Hears::Crossed(Box::new(made));
        }
        sourced(&mut world, super::lapsed(user, 0))?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        peer.driven.drive(made.into_iter().collect())?;
        world.settle()?;
        let runs = ran(&mut world, &mut seen)?;
        let out = world.peers.get(1).ok_or("no bob")?.driven.core.standing();
        let mut faults = Vec::new();
        if crossing {
            faults.extend(kept(&mut world, user)?);
        }
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let heard = format!("{:?}", peer.driven.settled(call));
        let (expected, answer): (&[&str], _) = if crossing {
            (&[], "signedOut")
        } else {
            (&["notes as no one"], "Returned")
        };
        if matches!(peer.hears, Hears::Crossed(_)) {
            faults.push("the host never heard of the give-up".to_owned());
        }
        if runs != expected || !heard.contains(answer) {
            faults.push(format!("the save ran {runs:?}, its caller heard {heard}"));
        }
        if out == held {
            faults.push(format!("the store still holds Bob's {held}"));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// Bob's save, under a key his page staged, reaches the core as the link gives him up, before his
/// host hears of it. It is refused `signedOut` and kept once; the page dies unheard, he signs in
/// again, and the next page hands the key over: it hears that refusal and nothing runs. Where the
/// save had `ended` in a run before, each hand hears that run's answer and no refusal is kept
/// (docs/spec/sync/auth/switch.yaml, Refused; docs/spec/runtime/tabs.yaml, Receipt).
fn regiven(pack: &str, program: &str, dir: &Path, ended: bool) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let key = "m00000000".to_owned();
        let keys = std::slice::from_ref(&key);
        let provider = world.peers.get(1).ok_or("no bob")?.provider;
        super::rejoined::attached(&mut world, "first", 1, &[])?;
        if ended {
            handed(&mut world, provider, &key)?;
            super::rejoined::attached(&mut world, "again", 2, keys)?;
        }
        let mut seen = world.socket.applied()?.len();
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let crossed = peer.driven.next_call();
        peer.hears = Hears::Crossed(Box::new(CoreInput::Call {
            call: crossed,
            request: super::rejoined::seed(0, &key, provider),
        }));
        sourced(&mut world, super::lapsed("bob", 0))?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        if matches!(peer.hears, Hears::Crossed(_)) {
            return Err("the host never heard of the give-up".to_owned());
        }
        let first = format!("{:?}", peer.driven.settled(crossed));
        peer.driven.drive(vec![CoreInput::Gone {
            worker: if ended { "again" } else { "first" }.to_owned(),
        }])?;
        sourced(&mut world, token("bob"))?;
        super::rejoined::attached(&mut world, "second", 3, keys)?;
        let second = handed(&mut world, provider, &key)?;
        let runs = ran(&mut world, &mut seen)?;
        let core = &world.peers.get(1).ok_or("no bob")?.driven.core;
        let path = super::rejoined::seed(0, &key, provider).name;
        let kept = core
            .refused_all()
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|revision| revision.get("path").and_then(Value::as_str) == Some(&path))
            .count();
        let told = if ended { "Returned" } else { "signedOut" };
        let sound = runs.is_empty()
            && kept == usize::from(!ended)
            && first.contains(told)
            && second.contains(told);
        Ok(if sound {
            Vec::new()
        } else {
            vec![format!(
                "the save heard {first} then {second}, ran {runs:?} and is kept refused {kept} times"
            )]
        })
    })();
    world.socket.close();
    ran
}

/// The gates of [`regiven`].
fn regives(pack: &str, program: &str, dir: &Path) -> [bool; 2] {
    [
        (
            "regiven",
            "a save refused as its maker was given up is kept once and never runs again",
            false,
        ),
        (
            "regiven-ended",
            "a save that ran hears its run's answer though its maker was given up since",
            true,
        ),
    ]
    .map(|(name, gate, ended)| row(dir, name, gate, &|at| regiven(pack, program, at, ended)))
}

/// Bob's save under `key`, handed to his core as `provider` and settled: what its caller heard.
fn handed(world: &mut World, provider: u32, key: &str) -> Result<String, String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let call = peer.driven.next_call();
    let request = super::rejoined::seed(0, key, provider);
    peer.driven.drive(vec![CoreInput::Call { call, request }])?;
    world.settle()?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    Ok(format!("{:?}", peer.driven.settled(call)))
}

/// What Bob's device kept of a sealed save its store's own account did not make.
struct Withheld {
    /// The faults of a save sealed with that account's keys, kept plain, run, or a sender signed.
    faults: Vec<String>,
    /// Whether the revision holds no sealed argument but a stand-in, the typed value gone.
    lost: bool,
}

/// Whom the link gave up before a [`withheld`] save, beside the Bob the store stands for by then.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Given {
    /// Carol, for whom the store never stood.
    Unheld,
    /// Carol, whom the store stood for until it moved to him.
    Left,
    /// Bob himself, on another of his tabs.
    Own,
}

/// The call that makes its caller a vault, `keyed` or keyless.
fn vault_call(keyed: bool) -> (&'static str, Value) {
    if keyed {
        (
            "vaults:rooted",
            object(&[
                ("seats", Value::Float64(1.0)),
                ("count", Value::Float64(0.0)),
            ]),
        )
    } else {
        ("vaults:keyless", object(&[("run", text(RUN))]))
    }
}

/// A vault Bob makes on a second tab of his device he signs in, `keyed` or keyless.
fn vaulted(world: &mut World, keyed: bool) -> Result<Value, String> {
    let (name, args) = vault_call(keyed);
    let made = gated(world, (1, Tab::Signed("bob")), name, &args)?;
    world.settle()?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let Some(CoreAnswer::Returned { value }) = peer.driven.settled(made) else {
        return Err("Bob's vault never landed".to_owned());
    };
    Value::decode(&value).map_err(|error| format!("{error:?}"))
}

/// The device's own provider's save of a pay sealed to `vault`, handed to its core: its call.
fn stocked(peer: &mut Peer, vault: Value) -> Result<u32, String> {
    let call = peer.driven.next_call();
    let provider = peer.provider;
    let args = object(&[
        ("vault", vault),
        ("count", Value::Float64(1.0)),
        ("pay", pay()),
    ]);
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand: Stand::Provider { provider },
            ..request(CallKind::Mutation, STOCKED, &args)
        },
    }])?;
    Ok(call)
}

/// The faults of the `pay` kept of a save Bob did not make: plain, or sealed under one of the
/// `senders` the deployment holds, all his device's, or a sender signed past the `before` it held.
fn disclosed(
    pay: &Value,
    senders: &[serde_json::Value],
    before: usize,
) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    if holds_salary(pay) {
        faults.push("the save is kept with its sealed argument plain".to_owned());
    }
    if let Value::Bytes(envelope) = pay {
        let under = seal::sealed_under(envelope).map_err(|error| error.to_string())?;
        let handle = Hex::encode(&under.handle);
        if senders.iter().any(|sender| {
            sender["sender"]
                .as_str()
                .is_some_and(|id| id.starts_with(&handle))
        }) {
            faults.push("the save is kept sealed under a sender of Bob's".to_owned());
        }
    }
    if senders.len() != before {
        faults.push(format!(
            "Bob's device signed {} senders for the save",
            senders.len() - before
        ));
    }
    Ok(faults)
}

/// A sealed save on Bob's device made as `given`, once the link gave that account up and its tab
/// hid, its host yet to hear, so the store stands for the Bob a second tab signs in, his keys
/// loaded. Its audience is a vault of his, `keyed` or keyless. The save is kept: his own as his
/// commit would seal it, and Carol's neither sealed under a sender of his nor plain, his device
/// signing no sender for it (docs/spec/mutations/revisions.yaml, Called;
/// docs/spec/fields/sealed.yaml, Laid).
fn withheld(
    pack: &str,
    program: &str,
    dir: &Path,
    (given, keyed): (Given, bool),
) -> Result<Withheld, String> {
    let maker = if given == Given::Own { "bob" } else { "carol" };
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Withheld, String> {
        let vault = vaulted(&mut world, keyed)?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let held = peer.driven.core.standing();
        if given != Given::Unheld {
            sourced(&mut world, token(maker))?;
        }
        let mut seen = world.socket.applied()?.len();
        let before = world.socket.rows("senders")?.len();
        world.peers.get_mut(1).ok_or("no bob")?.hears = Hears::Late;
        sourced(&mut world, super::lapsed(maker, 0))?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Visibility {
            provider,
            visible: false,
        }])?;
        world.settle()?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        if !peer.driven.given_up(peer.provider) || peer.driven.core.standing() != held {
            return Err(format!(
                "the store stands in {}, not Bob's {held}, {maker} given up: {}",
                peer.driven.core.standing(),
                peer.driven.given_up(peer.provider)
            ));
        }
        let call = stocked(peer, vault)?;
        peer.hears = Hears::Promptly;
        world.settle()?;
        let runs = ran(&mut world, &mut seen)?;
        let senders = world.socket.rows("senders")?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let heard = format!("{:?}", peer.driven.settled(call));
        // The tab closes, so the store stands where the save is kept: signed out, or in the
        // partition of the maker it held.
        let (provider, _) = peer.tab.take().ok_or("no tab")?;
        peer.driven.drive(vec![CoreInput::Retire { provider }])?;
        world.settle()?;
        if given != Given::Unheld {
            sourced(&mut world, token(maker))?;
        }
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let kept: Vec<Value> = peer
            .driven
            .core
            .refused_all()
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|revision| revision.get("path").and_then(Value::as_str) == Some(STOCKED))
            .filter_map(|revision| revision.get("data")?.get("args")?.get("pay").cloned())
            .collect();
        let [pay] = kept.as_slice() else {
            return Err(format!(
                "the device keeps {} revisions of the save, its caller heard {heard}",
                kept.len()
            ));
        };
        let mut faults = Vec::new();
        if !runs.is_empty() || !heard.contains("signedOut") {
            faults.push(format!("the save ran {runs:?}, its caller heard {heard}"));
        }
        if given == Given::Own {
            if !matches!(pay, Value::Bytes(_)) {
                faults.push(format!(
                    "Bob's own save is kept with its sealed argument {pay:?}"
                ));
            }
            return Ok(Withheld {
                faults,
                lost: false,
            });
        }
        faults.extend(disclosed(pay, &senders, before)?);
        Ok(Withheld {
            faults,
            lost: *pay == Value::Null,
        })
    })();
    world.socket.close();
    ran
}

/// The sealed pay of the one [`STOCKED`] call the closed store at `path` holds waiting, under the
/// partition its core stood in, `standing`.
fn waiting_pay(path: &Path, standing: &str) -> Result<Value, String> {
    let store = storage::EmbeddedStore::open(
        &path.to_string_lossy(),
        "",
        standing,
        super::super::device::entropy(),
        crate::KEY,
        super::super::device::now(1),
    )
    .map_err(|error| error.to_string())?;
    let requeued = store
        .outbox()
        .carry(&[], &[])
        .map_err(|error| error.to_string())?;
    store.close().map_err(|error| error.to_string())?;
    let held: Vec<Value> = (requeued.waiting.iter().map(|(carried, ..)| carried))
        .chain(requeued.loading.iter().map(|(carried, _)| carried))
        .filter(|carried| carried.path == STOCKED)
        .filter_map(|carried| carried.args.get("pay")?.get(storage::LAID).cloned())
        .collect();
    match <[Value; 1]>::try_from(held) {
        Ok([pay]) => Ok(pay),
        Err(held) => Err(format!("the outbox holds {} of the save", held.len())),
    }
}

/// How a [`lent`] save's wait ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// Carol's tab comes back into view and Bob's leaves it while the app runs on.
    Shown,
    /// The device relaunches, Carol its one tab.
    Relaunched,
}

/// A vault of `owner`'s, `keyed` or keyless, on Bob's device, left with Carol signed in on its own
/// hidden tab and Bob on a second, which holds the store.
fn lending(world: &mut World, owner: &str, keyed: bool) -> Result<Value, String> {
    let vault = if owner == "bob" {
        vaulted(world, keyed)?
    } else {
        sourced(world, token("carol"))?;
        let (name, args) = vault_call(keyed);
        let vault = world.call(1, CallKind::Mutation, name, &args)?;
        world.settle()?;
        let flag = object(&[("run", text(RUN))]);
        gated(world, (1, Tab::Signed("bob")), FLAG, &flag)?;
        world.settle()?;
        vault
    };
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Visibility {
        provider,
        visible: false,
    }])?;
    world.settle()?;
    if owner == "bob" {
        sourced(world, token("carol"))?;
    }
    Ok(vault)
}

/// The faults of the waiting `call` once Carol's tab shows and Bob's hides: it lands once with its
/// pay, and its caller hears its result.
fn landed(world: &mut World, call: u32) -> Result<Vec<String>, String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let (tab, _) = peer.tab.clone().ok_or("no tab")?;
    let turns = [(tab, false), (peer.provider, true)]
        .map(|(provider, visible)| CoreInput::Visibility { provider, visible });
    peer.driven.drive(turns.into())?;
    world.settle()?;
    let sent = world.socket.rows("secrets")?;
    let heard = world.peers.get_mut(1).ok_or("no bob")?.driven.settled(call);
    let whole = matches!(sent.as_slice(), [row] if !row["pay"].is_null());
    Ok(
        if whole && matches!(heard, Some(CoreAnswer::Returned { .. })) {
            Vec::new()
        } else {
            vec![format!(
                "the save landed {sent:?}, its caller heard {heard:?}"
            )]
        },
    )
}

/// When a [`lent`] save's own token read names Carol.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    /// Before she makes it.
    Named,
    /// While it waits, Bob's keys loaded, so the core lays it again naming her.
    Late,
}

/// Carol's sealed save on Bob's device while his second tab holds the store, his keys loaded, so it
/// waits for hers, its audience a vault of `owner`'s, `keyed` or keyless. The outbox holds it
/// neither sealed under a sender of Bob's nor plain, and his device signs no sender for it. Shown
/// again while the app runs, she sends it once with what she typed. Relaunched, it is never sent
/// without it: it ends refused, kept in her partition as a `rejected` revision
/// (docs/spec/fields/sealed.yaml, Laid; docs/spec/storage/outbox.md, Parked).
fn lent(
    pack: &str,
    program: &str,
    dir: &Path,
    ((owner, keyed), read, wait): ((&str, bool), Read, Wait),
) -> Result<Withheld, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Withheld, String> {
        let vault = lending(&mut world, owner, keyed)?;
        let before = world.socket.rows("senders")?.len();
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let standing = peer.driven.core.standing();
        let held = if read == Read::Late {
            let auth = peer.driven.next_call();
            let provider = peer.provider;
            peer.driven.drive(vec![CoreInput::Auth {
                call: auth,
                provider,
                source: true,
                fresh: true,
            }])?;
            asks(peer)?
        } else {
            Vec::new()
        };
        let call = stocked(peer, vault)?;
        let named = held
            .into_iter()
            .map(|op| peer.answer(op, peer.provider, None))
            .collect();
        peer.driven.drive(named)?;
        world.settle()?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        if let Some(heard) = peer.driven.settled(call) {
            return Err(format!("the save never waited, its caller heard {heard:?}"));
        }
        let senders = world.socket.rows("senders")?;
        let mut faults = Vec::new();
        if wait == Wait::Shown {
            faults.extend(landed(&mut world, call)?);
            return Ok(Withheld {
                faults,
                lost: false,
            });
        }
        let laid = std::cell::RefCell::new(Value::Null);
        world.peers.get_mut(1).ok_or("no bob")?.tab = None;
        world.restart_between(1, true, &|path| {
            *laid.borrow_mut() = waiting_pay(path, &standing)?;
            Ok(())
        })?;
        world.settle()?;
        faults.extend(disclosed(&laid.into_inner(), &senders, before)?);
        let sent = world.socket.rows("secrets")?;
        if !sent.is_empty() {
            faults.push(format!("the save was sent past its text's loss: {sent:?}"));
        }
        let kept: Vec<(Option<Value>, Option<Value>)> = world
            .peers
            .get(1)
            .ok_or("no bob")?
            .driven
            .core
            .refused_all()
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|revision| revision.get("path").and_then(Value::as_str) == Some(STOCKED))
            .map(|revision| {
                let pay = |data: &Value| data.get("args")?.get("pay").cloned();
                (
                    revision.get("code").cloned(),
                    revision.get("data").and_then(pay),
                )
            })
            .collect();
        let [(Some(Value::String(code)), pay)] = kept.as_slice() else {
            faults.push(format!(
                "the device keeps {} refusals of the save",
                kept.len()
            ));
            return Ok(Withheld { faults, lost: true });
        };
        if code != "EMBEDDED_UNHELD" {
            faults.push(format!("the save is kept refused with {code}"));
        }
        Ok(Withheld {
            faults,
            lost: matches!(pay, None | Some(Value::Null)),
        })
    })();
    world.socket.close();
    ran
}

/// Bob's save in the turn his app clears his source, before the store has left him: it is no one's
/// and runs once signed out, as one made a turn later does (docs/spec/runtime/kernel.yaml, Gated).
fn cleared(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let mut seen = world.socket.applied()?.len();
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let auth = peer.driven.next_call();
        let provider = peer.provider;
        let (call, made) = flagged(peer);
        peer.driven.drive(vec![
            CoreInput::Auth {
                call: auth,
                provider,
                source: false,
                fresh: true,
            },
            made,
        ])?;
        world.settle()?;
        let runs = ran(&mut world, &mut seen)?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let heard = format!("{:?}", peer.driven.settled(call));
        Ok(
            if runs == ["notes as no one"] && heard.contains("Returned") {
                Vec::new()
            } else {
                vec![format!("the save ran {runs:?}, its caller heard {heard}")]
            },
        )
    })();
    world.socket.close();
    ran
}

/// Saves Bob's app makes with its source cleared as Alice's tab beside it signs in, one before the
/// store stands for her and one after: they are no one's, so her admission neither runs nor refuses
/// them, and each runs once signed out as her tab hides (docs/spec/runtime/kernel.yaml, Gated).
fn beside(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let auth = peer.driven.next_call();
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Auth {
            call: auth,
            provider,
            source: false,
            fresh: true,
        }])?;
        world.settle()?;
        let mut seen = world.socket.applied()?.len();
        let flag = object(&[("run", text(RUN))]);
        gated(&mut world, (1, Tab::Signed("alice")), FLAG, &flag)?;
        let mut resting = vec![false; world.peers.len()];
        for _ in 0..2 {
            world.round(&mut resting)?;
        }
        let mut saves = Vec::new();
        for _ in 0..2 {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            let (call, made) = flagged(peer);
            peer.driven.drive(vec![made])?;
            saves.push(call);
            world.settle()?;
        }
        let mut faults = Vec::new();
        let runs = ran(&mut world, &mut seen)?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        for call in &saves {
            if let Some(heard) = peer.driven.settled(*call) {
                faults.push(format!(
                    "a save answered {heard:?} while alice held the store"
                ));
            }
        }
        let (alice, _) = peer.tab.clone().ok_or("no alice tab")?;
        peer.driven.drive(vec![CoreInput::Visibility {
            provider: alice,
            visible: false,
        }])?;
        world.settle()?;
        let after = ran(&mut world, &mut seen)?;
        if runs != ["notes as session-alice"] || after != ["notes as no one", "notes as no one"] {
            faults.push(format!(
                "beside alice the saves ran {runs:?}, and {after:?} once she hid"
            ));
        }
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        for call in saves {
            let heard = peer.driven.settled(call);
            if !matches!(heard, Some(CoreAnswer::Returned { .. })) {
                faults.push(format!("a save heard {heard:?} once alice hid"));
            }
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// What came before the save of [`rehanded`] waits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    Nothing,
    /// It ran, and waits as its replay.
    Ended,
    /// Bob's partition was cleared.
    Cleared,
}

/// The page of `who` dies with a save waiting while Alice's tab holds Bob's device, and `who`'s other
/// page signs out: the save is refused, its page's key still staged. Signed in again, the next page
/// hands the key over. What is wrong with where the refusal is kept, Bob's own partition or, for a
/// person the store never held, the signed-out one, and with what the key handed over again does:
/// it hears the refusal and never runs, or, where the save had `ended` in a run before and waited
/// as its replay, the run's answer, no refusal of it kept. A clear of his partition `before` the save
/// changes nothing of it (docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/mutations/revisions.yaml, Called;
/// docs/spec/runtime/tabs.yaml, Receipt, Carried; docs/spec/runtime/kernel.yaml, Gated).
fn rehanded(
    (pack, program): (&str, &str),
    dir: &Path,
    (who, before): (&str, Before),
) -> Result<Vec<String>, String> {
    let ended = before == Before::Ended;
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let key = "m00000000".to_owned();
        let bobs = world.peers.get(1).ok_or("no bob")?.driven.core.standing();
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let own = peer.provider;
        peer.token = token(who);
        signs(peer, own, true)?;
        let mut first = paged(&mut world, who, "first", 1, &[])?;
        if ended {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            let call = peer.driven.next_call();
            let request = super::rejoined::seed(0, &key, first);
            peer.driven.drive(vec![CoreInput::Call { call, request }])?;
            world.settle()?;
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            peer.driven.drive(vec![CoreInput::Gone {
                worker: "first".to_owned(),
            }])?;
            first = paged(&mut world, who, "again", 2, std::slice::from_ref(&key))?;
        }
        if before == Before::Cleared {
            emptied(&mut world)?;
        }
        let worker = if ended { "again" } else { "first" };
        let Stranded {
            durable,
            alice,
            alices,
            mut seen,
        } = stranded(&mut world, (worker, first), &key)?;
        let path = super::rejoined::seed(0, &key, first).name;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let core = &peer.driven.core;
        let live = core.live().map_err(|error| error.to_string())?;
        let kept = |partition: &str| {
            core.called_in(partition, &durable, &path)
                .map(|args| args.is_some())
                .map_err(|error| error.to_string())
        };
        let out = core
            .called_signed_out(&durable, &path)
            .map_err(|error| error.to_string())?
            .is_some();
        let found = (kept(&bobs)?, kept(&alices)?, out, live);
        let mut faults = Vec::new();
        if found != (who == "bob" && !ended, false, who != "bob", 0) {
            faults.push(format!(
                "{who}'s refused save is kept (as Bob, as Alice, signed out) {:?}, {live} calls left laid",
                (found.0, found.1, found.2)
            ));
        }
        peer.driven
            .drive(vec![CoreInput::Retire { provider: alice }])?;
        let second = paged(&mut world, who, "second", 3, std::slice::from_ref(&key))?;
        world.settle()?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let call = peer.driven.next_call();
        let request = super::rejoined::seed(0, &key, second);
        peer.driven.drive(vec![CoreInput::Call { call, request }])?;
        world.settle()?;
        let runs = ran(&mut world, &mut seen)?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let heard = format!("{:?}", peer.driven.settled(call));
        let told: &[&str] = if ended {
            &["Returned"]
        } else {
            &["EMBEDDED_REJECTED", "signedOut"]
        };
        if !runs.is_empty() || !told.iter().all(|told| heard.contains(told)) {
            faults.push(format!(
                "{who}'s refused save ran {runs:?} once handed over again, its caller heard {heard}"
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// A save refused while it waited under Alice's account.
struct Stranded {
    durable: String,
    alice: u32,
    alices: String,
    /// The runs the deployment had applied before the save was made.
    seen: usize,
}

/// Alice's tab takes the store of Bob's device, the page `worker` makes the save of `key` as its
/// `provider`, which waits, and dies; then the device's own source is cleared, which refuses it.
fn stranded(
    world: &mut World,
    (worker, provider): (&str, u32),
    key: &str,
) -> Result<Stranded, String> {
    let flag = object(&[("run", text(RUN))]);
    gated(world, (1, Tab::Signed("alice")), FLAG, &flag)?;
    world.settle()?;
    let seen = world.socket.applied()?.len();
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let (alice, _) = peer.tab.clone().ok_or("no alice tab")?;
    let alices = peer.driven.core.standing();
    let call = peer.driven.next_call();
    let request = super::rejoined::seed(0, key, provider);
    peer.driven.drive(vec![CoreInput::Call { call, request }])?;
    if let Some(heard) = peer.driven.settled(call) {
        return Err(format!("the save did not wait: {heard:?}"));
    }
    let durable = peer
        .driven
        .core
        .durable_of(call)
        .ok_or("the waiting save is not laid")?
        .to_owned();
    peer.driven.drive(vec![CoreInput::Gone {
        worker: worker.to_owned(),
    }])?;
    signs(peer, peer.provider, false)?;
    world.settle()?;
    Ok(Stranded {
        durable,
        alice,
        alices,
        seen,
    })
}

/// Bob's save is refused as it waits under Alice's account, its key still staged, and his next page
/// hands it over only to wait and be refused the same way: it ended once, so his device keeps one
/// refusal of it, and it never runs (docs/spec/runtime/tabs.yaml, Receipt;
/// docs/spec/mutations/revisions.yaml, Refused).
fn twice(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let key = "m00000000".to_owned();
        let mut runs = Vec::new();
        let mut laid = Vec::new();
        for (at, worker) in [(1, "first"), (2, "second")] {
            let keys = if at == 1 {
                &[][..]
            } else {
                std::slice::from_ref(&key)
            };
            let provider = paged(&mut world, "bob", worker, at, keys)?;
            world.settle()?;
            let mut refused = stranded(&mut world, (worker, provider), &key)?;
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            let live = peer.driven.core.live().map_err(|error| error.to_string())?;
            if live != 0 {
                return Err(format!("{worker}: {live} calls are left laid"));
            }
            peer.driven.drive(vec![CoreInput::Retire {
                provider: refused.alice,
            }])?;
            signs(peer, peer.provider, true)?;
            world.settle()?;
            runs.extend(ran(&mut world, &mut refused.seen)?);
            laid.push(refused.durable);
        }
        if laid.first() == laid.last() {
            return Err("the save was not laid again".to_owned());
        }
        let core = &world.peers.get(1).ok_or("no bob")?.driven.core;
        let path = super::rejoined::seed(0, &key, 0).name;
        let kept = core
            .refused_all()
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|revision| revision.get("path").and_then(Value::as_str) == Some(&path))
            .count();
        Ok(if kept == 1 && runs.is_empty() {
            Vec::new()
        } else {
            vec![format!("the save ran {runs:?}, {kept} refusals of it kept")]
        })
    })();
    world.socket.close();
    ran
}

/// Bob's page dies with a save on its way to the deployment, which refuses it: no caller is left to
/// hear it, so his device keeps the refusal, and his next page, handed the key, hears it too
/// (docs/spec/mutations/revisions.yaml, Called; docs/spec/runtime/tabs.yaml, Receipt).
fn unheard(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let claim = |refuse: bool| {
            object(&[
                ("run", text(RUN)),
                ("n", Value::Float64(0.0)),
                ("body", text("held")),
                ("refuse", Value::Boolean(refuse)),
            ])
        };
        let path = "reads:claim";
        let key = "m00000000".to_owned();
        world.call(1, CallKind::Mutation, path, &claim(false))?;
        world.settle()?;
        let page = |world: &mut World, worker: &str, at: i64, keys: &[String]| {
            let provider = paged(world, "bob", worker, at, keys)?;
            world.settle()?;
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            let call = peer.driven.next_call();
            let request = CallRequest {
                name: path.to_owned(),
                args: claim(true).encode(),
                ..super::rejoined::seed(0, &key, provider)
            };
            peer.driven.drive(vec![CoreInput::Call { call, request }])?;
            Ok::<_, String>(call)
        };
        let call = page(&mut world, "first", 1, &[])?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        if let Some(heard) = peer.driven.settled(call) {
            return Err(format!("the claim was not forwarded: {heard:?}"));
        }
        let durable = peer
            .driven
            .core
            .durable_of(call)
            .ok_or("the forwarded claim is not laid")?
            .to_owned();
        peer.driven.drive(vec![CoreInput::Gone {
            worker: "first".to_owned(),
        }])?;
        world.settle()?;
        let core = &world.peers.get(1).ok_or("no bob")?.driven.core;
        let kept = core
            .called_in(&core.standing(), &durable, path)
            .map_err(|error| error.to_string())?;
        let live = core.live().map_err(|error| error.to_string())?;
        let mut faults = Vec::new();
        if kept.is_none() || live != 0 {
            faults.push(format!(
                "the refused claim is kept as {kept:?}, {live} calls left laid"
            ));
        }
        let call = page(&mut world, "second", 2, std::slice::from_ref(&key))?;
        world.settle()?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let heard = format!("{:?}", peer.driven.settled(call));
        if !heard.contains("taken") {
            faults.push(format!("handed over again, the claim heard {heard}"));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The page `worker` of Bob's device, attached and signed in as `who`: its provider.
fn paged(
    world: &mut World,
    who: &str,
    worker: &str,
    at: i64,
    keys: &[String],
) -> Result<u32, String> {
    let provider = super::rejoined::attached(world, worker, at, keys)?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    peer.tab = Some((provider, token(who)));
    signs(peer, provider, true)?;
    Ok(provider)
}

/// The partition Bob's store stands in, cleared.
fn emptied(world: &mut World) -> Result<(), String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Reset { call }])?;
    if !matches!(peer.driven.settled(call), Some(CoreAnswer::Done)) {
        return Err("the clear was not answered".to_owned());
    }
    world.settle()
}

/// The gates of [`rehanded`].
fn rehands(pack: &str, program: &str, dir: &Path) -> [bool; 4] {
    [
        (
            "rehanded",
            "a save refused under another account is kept as its maker's and never runs again",
            ("bob", Before::Nothing),
        ),
        (
            "rehanded-unheld",
            "one of a person the store never held is kept signed out and never runs again",
            ("carol", Before::Nothing),
        ),
        (
            "rehanded-ended",
            "a save that ran is kept refused nowhere once its waiting replay is refused",
            ("bob", Before::Ended),
        ),
        (
            "rehanded-cleared",
            "a save refused after its maker cleared his partition is kept for him and no one else",
            ("bob", Before::Cleared),
        ),
    ]
    .map(|(name, gate, case)| row(dir, name, gate, &|at| rehanded((pack, program), at, case)))
}

/// `provider`'s source set on the device of `peer`, or cleared.
fn signs(peer: &mut Peer, provider: u32, source: bool) -> Result<(), String> {
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Auth {
        call,
        provider,
        source,
        fresh: true,
    }])
}

/// Bob's device relaunched offline, its source's first read failing, and the save he then makes on
/// the guess of the store's person: its call.
fn unreached(world: &mut World) -> Result<u32, String> {
    world.relaunched(1, false, &mut |driven| driven.relaunch_crashed(true))?;
    world.socket.heard = Some(Vec::new());
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let failed = asks(peer)?.into_iter().map(unfetched).collect();
    peer.driven.drive(failed)?;
    let (call, made) = flagged(peer);
    peer.driven.drive(vec![made])?;
    world.settle()?;
    Ok(call)
}

/// Bob's save made on his store's guess after an offline relaunch ([`unreached`]); back online the
/// link's dial reads his token, which the deployment admits: the save runs once as Bob and its
/// caller hears its result (Guessed call binding, case 3; docs/spec/runtime/kernel.yaml, Gated).
fn reopened(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let call = unreached(&mut world)?;
        world.network(1, true)?;
        let pushed = pushed(&mut world, FLAG);
        let heard = format!(
            "{:?}",
            world.peers.get_mut(1).ok_or("no bob")?.driven.settled(call)
        );
        Ok(if pushed == 1 && heard.contains("Returned") {
            Vec::new()
        } else {
            vec![format!(
                "the save made offline was pushed {pushed} times, its caller heard {heard}"
            )]
        })
    })();
    world.socket.close();
    ran
}

/// Bob's save made on his store's guess ([`unreached`]), his device relaunched before any read,
/// whose next names Carol, then Bob signed in again: no read named the save's person, so the
/// relaunch makes no binding of the guess, and the save is never pushed and is kept as a signed-out
/// revision with its arguments (docs/spec/runtime/kernel.yaml, Gated;
/// docs/spec/mutations/revisions.yaml, Called).
fn relaunched(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let mut seen = world.socket.applied()?.len();
        let call = unreached(&mut world)?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let durable = peer
            .driven
            .core
            .durable_of(call)
            .ok_or("the save was laid under no durable id")?
            .to_owned();
        peer.token = token("carol");
        world.relaunched(1, true, &mut |driven| driven.relaunch_crashed(true))?;
        world.settle()?;
        sourced(&mut world, token("bob"))?;
        let runs = ran(&mut world, &mut seen)?;
        let kept = world
            .peers
            .get(1)
            .ok_or("no bob")?
            .driven
            .core
            .called_signed_out(&durable, FLAG)
            .map_err(|error| error.to_string())?;
        let mut faults = Vec::new();
        if !runs.is_empty() {
            faults.push(format!("the guessed save ran: {runs:?}"));
        }
        if matches!(kept, None | Some(Value::Null)) {
            faults.push(format!("the store keeps {kept:?} of its arguments"));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The faults of a save Bob's device makes now, his store gone from him: it runs once as no one.
fn signed_out(world: &mut World, seen: &mut usize) -> Result<Vec<String>, String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let (call, made) = flagged(peer);
    peer.driven.drive(vec![made])?;
    world.settle()?;
    let runs = ran(world, seen)?;
    let heard = world.peers.get_mut(1).ok_or("no bob")?.driven.settled(call);
    Ok(
        if runs == ["notes as no one"] && matches!(heard, Some(CoreAnswer::Returned { .. })) {
            Vec::new()
        } else {
            vec![format!(
                "a save made once the store left Bob ran {runs:?}, its caller heard {heard:?}"
            )]
        },
    )
}

/// The read a call is made behind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Behind {
    /// The link's, which names Carol after the core's own named Bob.
    Named,
    /// The link's, which names Bob signed in again after the core's own named him, no later read
    /// answered.
    Again,
    /// The link's, which names no one even forced after the core's own named Bob.
    Unnamed,
    /// The link's, which names no one even forced while the core's own is in flight, which then
    /// names Carol.
    Crossed,
    /// [`Self::Crossed`], the call made before the link's forced read answers.
    Waited,
    /// The link's first of two asked together, which names Carol after the core's own failed.
    Failed,
}

/// Bob's core asks a source for his own read and the link's, and a call made behind the link's is
/// made under it, not as whom the store still stands for: it runs once as whom the read named, or
/// once signed out where it named no one, as one made once the store has left Bob does; where the
/// core's own read then names Carol first it is refused `signedOut` and never runs, Bob back or not
/// (Guessed call binding; docs/spec/runtime/kernel.yaml, Gated).
fn dialed(pack: &str, program: &str, dir: &Path, behind: Behind) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let mut seen = world.socket.applied()?.len();
        if behind == Behind::Failed {
            world.relaunched(1, true, &mut |driven| driven.relaunch_crashed(true))?;
        } else {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            let call = peer.driven.next_call();
            let provider = peer.provider;
            peer.driven.drive(vec![CoreInput::Auth {
                call,
                provider,
                source: true,
                fresh: true,
            }])?;
        }
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let provider = peer.provider;
        let asked = asks(peer)?;
        let [own, link, after @ ..] = asked.as_slice() else {
            return Err(format!("the source was asked for {asked:?} alone"));
        };
        if after.is_empty() == (behind == Behind::Failed) {
            return Err(format!("the source was asked for {asked:?}"));
        }
        match behind {
            Behind::Crossed | Behind::Waited => {}
            Behind::Failed => peer.driven.drive(vec![unfetched(*own)])?,
            Behind::Named | Behind::Again | Behind::Unnamed => {
                let answer = peer.answer(*own, provider, None);
                peer.driven.drive(vec![answer])?;
            }
        }
        peer.token = match behind {
            Behind::Unnamed | Behind::Crossed | Behind::Waited => String::new(),
            Behind::Again => again("bob"),
            Behind::Named | Behind::Failed => token("carol"),
        };
        let read = peer.answer(*link, provider, None);
        let mut turn = if matches!(behind, Behind::Unnamed | Behind::Crossed | Behind::Waited) {
            peer.driven.drive(vec![read])?;
            asks(peer)?
                .into_iter()
                .map(|op| peer.answer(op, provider, None))
                .collect()
        } else {
            vec![read]
        };
        let (call, made) = flagged(peer);
        if behind == Behind::Waited {
            turn.insert(0, made);
        } else {
            turn.push(made);
        }
        if matches!(behind, Behind::Crossed | Behind::Waited) {
            peer.token = token("carol");
            turn.push(peer.answer(*own, provider, None));
        }
        peer.driven.drive(turn)?;
        let rest = after
            .iter()
            .map(|op| peer.answer(*op, provider, None))
            .collect();
        peer.driven.drive(rest)?;
        if behind == Behind::Again {
            peer.unsigned = Some(provider);
        }
        world.settle()?;
        let away = ran(&mut world, &mut seen)?;
        let heard = format!(
            "{:?}",
            world.peers.get_mut(1).ok_or("no bob")?.driven.settled(call)
        );
        let mut faults = Vec::new();
        if behind == Behind::Unnamed {
            faults.extend(signed_out(&mut world, &mut seen)?);
        }
        world.peers.get_mut(1).ok_or("no bob")?.unsigned = None;
        sourced(&mut world, token("bob"))?;
        let back = ran(&mut world, &mut seen)?;
        let (expected, answer): (&[&str], _) = match behind {
            Behind::Unnamed => (&["notes as no one"], "Returned"),
            Behind::Crossed | Behind::Waited => (&[], "signedOut"),
            Behind::Again => (&["notes as session-bob.again"], "Returned"),
            Behind::Named | Behind::Failed => (&["notes as session-carol"], "Returned"),
        };
        if away != expected || !back.is_empty() || !heard.contains(answer) {
            faults.push(format!(
                "the call ran {away:?}, and {back:?} once Bob was back, its caller heard {heard}"
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// Bob's pay waits on his keys and his flag behind it when the link gives Carol's source up as
/// `refusal` says, whose reopened socket moves the store off Bob: neither is refused or run while
/// he is out, and each runs once as him when a read names him again
/// (docs/spec/sync/auth/switch.yaml, `PartitionedLane`, Refused;
/// docs/spec/sync/auth/partitions.yaml, Unpushed; docs/spec/runtime/kernel.yaml, Gated).
fn left(pack: &str, program: &str, dir: &Path, refusal: Refusal) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let (vault, secret) = seated(&mut world)?;
        let mut seen = world.socket.applied()?.len();
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let held = peer.driven.core.standing();
        let provider = peer.provider;
        let paid = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Call {
            call: paid,
            request: CallRequest {
                stand: Stand::Provider { provider },
                ..request(
                    CallKind::Mutation,
                    REPAID,
                    &object(&[
                        ("secret", secret),
                        ("vault", vault),
                        ("run", text(RUN)),
                        ("pay", pay()),
                    ]),
                )
            },
        }])?;
        let (flag, made) = flagged(peer);
        peer.driven.drive(vec![made])?;
        for call in [paid, flag] {
            if let Some(heard) = peer.driven.settled(call) {
                return Err(format!(
                    "a call of Bob's never waited, its caller heard {heard:?}"
                ));
            }
        }
        peer.refetched = refusal.refetched();
        sourced(&mut world, super::lapsed("carol", 0))?;
        let away = ran(&mut world, &mut seen)?;
        let peer = world.peers.get_mut(1).ok_or("no bob")?;
        let standing = peer.driven.core.standing();
        let out = [paid, flag].map(|call| format!("{:?}", peer.driven.settled(call)));
        peer.refetched.clear();
        sourced(&mut world, token("bob"))?;
        let mut back = ran(&mut world, &mut seen)?;
        back.sort();
        let mut faults = Vec::new();
        if standing == held {
            faults.push("the store never left Bob, so the row drove no move".to_owned());
        }
        if !away.is_empty() || out.iter().any(|heard| heard.contains("Failed")) {
            faults.push(format!(
                "while Bob was out his pay and flag ran {away:?}, their callers heard {out:?}"
            ));
        }
        if back != ["notes as session-bob", "vaults as session-bob"] {
            faults.push(format!("once Bob was back his pay and flag ran {back:?}"));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// A gate row run in `dir`'s `name`, a directory it creates alone and removes only once it made
/// it, so a directory already there is a fault it neither enters nor removes: whether no fault.
fn row(
    dir: &Path,
    name: &str,
    gate: &str,
    run: &dyn Fn(&Path) -> Result<Vec<String>, String>,
) -> bool {
    let at = dir.join(name);
    let faults = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::create_dir(&at))
        .map_or_else(
            |error| vec![format!("{}: {error}", at.display())],
            |()| {
                let faults = run(&at).unwrap_or_else(|error| vec![error]);
                std::fs::remove_dir_all(&at).ok();
                faults
            },
        );
    for fault in &faults {
        eprintln!("parked: {name}: {fault}");
    }
    bench_trace::exact("", gate, "faults", faults.len() as u64, 0)
}

/// [`replaced`] with Bob back on a later sign-in, a session of its own: nothing runs as Carol, and
/// his pay is pushed once, as on his own token (docs/spec/sync/auth/partitions.yaml, Principal).
fn resigned(pack: &str, program: &str, dir: &Path) -> bool {
    let resigned = swapped(pack, program, &dir.join("resigned"), &again("bob"));
    [
        bench_trace::exact(
            "",
            "admitted waiting writes run as another account, their account signed in again",
            "calls",
            resigned.foreign as u64,
            0,
        ),
        bench_trace::exact(
            "",
            "admitted waiting writes pushed once their account signed in again",
            "calls",
            resigned.returned as u64,
            1,
        ),
    ]
    .into_iter()
    .all(|pass| pass)
}

/// [`guessed`] with its read answered and with its read failed, each a row.
fn guesses(pack: &str, program: &str, dir: &Path) -> bool {
    [
        (
            "inflight",
            "a call made during its source's read runs as the account it names",
            false,
        ),
        (
            "admitted",
            "a guessed call's admission naming another account refuses it",
            true,
        ),
    ]
    .map(|(name, gate, failed)| row(dir, name, gate, &|at| guessed(pack, program, at, failed)))
    .into_iter()
    .all(|pass| pass)
}

/// [`refused`] and [`left`] for each way the link gives a source up, [`dialed`] for each read,
/// [`reopened`] and [`relaunched`], each a row.
fn refusals(pack: &str, program: &str, dir: &Path) -> bool {
    let refused = [
        (
            "refused",
            "a call of a person the link gives up on the refused token again is refused",
            Refusal::Same,
        ),
        (
            "attempts",
            "a call of a person refused past the link's attempts is refused",
            Refusal::Attempts,
        ),
        (
            "nobody",
            "a call of a person whose forced read after a refusal names no one is refused",
            Refusal::Nobody,
        ),
    ]
    .map(|(name, gate, refusal)| row(dir, name, gate, &|at| refused(pack, program, at, refusal)));
    let reopened = row(
        dir,
        "reopened",
        "a save made offline on a failed read runs once as the account the dial admits",
        &|at| reopened(pack, program, at),
    );
    let relaunched = row(
        dir,
        "relaunched",
        "a guessed save relaunched before any read never runs as the guess",
        &|at| relaunched(pack, program, at),
    );
    let dialed = [
        (
            "dialed",
            "a call made once the link read another account runs as that account",
            Behind::Named,
        ),
        (
            "again",
            "a call made once the link read its account signed in again runs once as it",
            Behind::Again,
        ),
        (
            "failed",
            "a call made once the first of the link's reads named another account runs as it",
            Behind::Failed,
        ),
        (
            "unnamed",
            "a call made once the link's forced read named no one runs signed out",
            Behind::Unnamed,
        ),
        (
            "crossed",
            "a call made once the link read no one never runs as the account a later read names",
            Behind::Crossed,
        ),
        (
            "waiting",
            "a call waiting as the link reads no one never runs as the account a later read names",
            Behind::Waited,
        ),
    ]
    .map(|(name, gate, behind)| row(dir, name, gate, &|at| dialed(pack, program, at, behind)));
    let left = [
        (
            "left-same",
            "writes of the account a give-up moves the store off land once it is back",
            Refusal::Same,
        ),
        (
            "left-attempts",
            "writes of the account the attempts' give-up moves the store off land once it is back",
            Refusal::Attempts,
        ),
        (
            "left-nobody",
            "writes of the account a tokenless give-up moves the store off land once it is back",
            Refusal::Nobody,
        ),
    ]
    .map(|(name, gate, refusal)| row(dir, name, gate, &|at| left(pack, program, at, refusal)));
    refused
        .into_iter()
        .chain(dialed)
        .chain(left)
        .chain([reopened, relaunched])
        .all(|pass| pass)
}

/// [`lent`] for each audience, each read and each end of its wait, each a row, beside the saves whose text a
/// relaunch lost.
fn lends(pack: &str, program: &str, dir: &Path) -> bool {
    let lost = std::cell::Cell::new(0);
    let rows = [
        (
            "lent",
            "a sealed save waiting on its account is never laid under the keys of the store's account",
            (("bob", true), Read::Named, Wait::Relaunched),
        ),
        (
            "lent-keyless",
            "a sealed save waiting on its account is never laid plain by the store account's view",
            (("bob", false), Read::Named, Wait::Relaunched),
        ),
        (
            "lent-own",
            "a sealed save relaunched without its text is never sent and is kept refused",
            (("carol", true), Read::Named, Wait::Relaunched),
        ),
        (
            "lent-own-keyless",
            "a keyless save relaunched without its text is never sent and is kept refused",
            (("carol", false), Read::Named, Wait::Relaunched),
        ),
        (
            "lent-shown",
            "a sealed save waiting on its account lands whole once its tab shows again",
            (("carol", true), Read::Named, Wait::Shown),
        ),
        (
            "lent-shown-keyless",
            "a keyless save waiting on its account lands whole once its tab shows again",
            (("carol", false), Read::Named, Wait::Shown),
        ),
        (
            "lent-late",
            "a waiting sealed save its read names late is never laid again under the store's keys",
            (("bob", true), Read::Late, Wait::Relaunched),
        ),
        (
            "lent-late-keyless",
            "a waiting sealed save its read names late is never laid again plain by the store's view",
            (("bob", false), Read::Late, Wait::Relaunched),
        ),
        (
            "lent-late-shown",
            "a waiting sealed save its read names late lands whole once its tab shows again",
            (("carol", true), Read::Late, Wait::Shown),
        ),
    ]
    .map(|(name, gate, made)| {
        row(dir, name, gate, &|at| {
            let kept = lent(pack, program, at, made)?;
            lost.set(lost.get() + u64::from(kept.lost));
            Ok(kept.faults)
        })
    });
    let kept = bench_trace::exact(
        "",
        "sealed saves waiting under another account relaunched without what was typed",
        "saves",
        lost.get(),
        0,
    );
    rows.into_iter().chain([kept]).all(|pass| pass)
}

/// [`given`] for each save beside a give-up, [`withheld`] for each audience, and [`cleared`], each a
/// row, beside the sealed saves kept without what was typed.
fn signouts(pack: &str, program: &str, dir: &Path) -> bool {
    let given = [
        (
            "given",
            "a save after the link gives up the store's own person runs signed out",
            ("bob", false),
        ),
        (
            "given-other",
            "a save after the link gives up another person runs signed out",
            ("carol", false),
        ),
        (
            "given-crossing",
            "a save made before its host hears of the give-up never runs and is kept",
            ("bob", true),
        ),
        (
            "given-crossing-other",
            "a save made before its host hears another's give-up never runs and is kept",
            ("carol", true),
        ),
    ]
    .map(|(name, gate, made)| row(dir, name, gate, &|at| given(pack, program, at, made)));
    let cleared = row(
        dir,
        "cleared",
        "a save made as its source clears runs signed out",
        &|at| cleared(pack, program, at),
    );
    let beside = row(
        dir,
        "beside",
        "saves of a cleared source wait out another tab's sign-in and run signed out",
        &|at| beside(pack, program, at),
    );
    let lost = std::cell::Cell::new(0);
    let withheld = [
        (
            "withheld",
            "a given-up account's sealed save is never kept under the keys of the store's account",
            (Given::Unheld, true),
        ),
        (
            "withheld-keyless",
            "a given-up account's sealed save is never kept plain by the store account's view",
            (Given::Unheld, false),
        ),
        (
            "withheld-moved",
            "a sealed save of an account the store left is never kept under its next account's keys",
            (Given::Left, true),
        ),
        (
            "withheld-moved-keyless",
            "a sealed save of an account the store left is never kept plain by its next one's view",
            (Given::Left, false),
        ),
        (
            "withheld-own",
            "a given-up account's sealed save is kept sealed where the store still holds its keys",
            (Given::Own, true),
        ),
    ]
    .map(|(name, gate, made)| {
        row(dir, name, gate, &|at| {
            let kept = withheld(pack, program, at, made)?;
            lost.set(lost.get() + u64::from(kept.lost));
            Ok(kept.faults)
        })
    });
    let kept = bench_trace::exact(
        "",
        "given-up accounts' sealed saves kept without what was typed",
        "saves",
        lost.get(),
        0,
    );
    given
        .into_iter()
        .chain(withheld)
        .chain([cleared, beside, kept])
        .chain(rehands(pack, program, dir))
        .chain([row(
            dir,
            "twice",
            "a save refused twice while it waits is kept refused once",
            &|at| twice(pack, program, at),
        )])
        .chain(regives(pack, program, dir))
        .chain([row(
            dir,
            "unheard",
            "a save the deployment refuses once its page died is kept refused",
            &|at| unheard(pack, program, at),
        )])
        .all(|pass| pass)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale parked <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("parked"),
        PathBuf::from,
    );
    let runs = [
        Close::Kept,
        Close::Crashed,
        Close::Refused,
        Close::Corrupted,
        Close::Unsynced,
        Close::Closed,
        Close::Gated,
    ]
    .map(|close| {
        let at = dir.join(close.name());
        let measured = measured(pack, program, &at, close);
        std::fs::remove_dir_all(&at).ok();
        measured
    });
    let [kept, crashed, refused, corrupted, unsynced, closed, gated] = runs.map(|run| {
        run.unwrap_or_else(|error| {
            eprintln!("parked: {error}");
            Pushed {
                plain: usize::MAX,
                ..Pushed::default()
            }
        })
    });
    let replaced = swapped(pack, program, &dir.join("replaced"), &token("bob"));
    let resigned = resigned(pack, program, &dir);
    let listed = row(&dir, "unread", "unread refusal listed signed out", &|at| {
        unread(pack, program, at)
    });
    let guesses = guesses(pack, program, &dir);
    let refusals = refusals(pack, program, &dir);
    let signouts = signouts(pack, program, &dir);
    let lends = lends(pack, program, &dir);
    let awaited = row(
        &dir,
        "awaiting",
        "a tab waiting on another account says why and runs back in view",
        &|at| awaiting(pack, program, at),
    );
    let reinstated = row(
        &dir,
        "reinstalled",
        "a client handed to a fresh core reads where its wait stands",
        &|at| reinstalled(pack, program, at),
    );
    let shown = |pushed: &Pushed| serde_json::json!({ "order": pushed.order, "ids": pushed.ids, "rejected": pushed.rejected, "answered": pushed.answered, "plain": pushed.plain });
    println!(
        "parked {}",
        serde_json::json!({ "kept": shown(&kept), "crashed": shown(&crashed), "refused": shown(&refused), "corrupted": shown(&corrupted), "unsynced": shown(&unsynced), "closed": shown(&closed), "gated": shown(&gated), "replaced": { "foreign": replaced.foreign, "returned": replaced.returned } })
    );
    let passes = passes(
        [
            &kept, &crashed, &refused, &corrupted, &unsynced, &closed, &gated,
        ],
        &replaced,
    )
    .map(|(name, count, bound)| bench_trace::exact("", name, "calls", count, bound));
    let n = 100;
    let visited = [n, 10 * n].map(|total| {
        let at = dir.join(format!("accounted-{total}"));
        let visited = accounted(pack, program, &at, total);
        std::fs::remove_dir_all(&at).ok();
        visited.inspect_err(|error| eprintln!("parked: {error}"))
    });
    let accounted = match visited {
        [Ok(small), Ok(large)] => bench_trace::flat(
            "",
            "same-account token calls visited",
            "waiting calls visited, all bound to its account and standing as a live provider",
            u64::from(n),
            small,
            large,
        ),
        _ => false,
    };
    if passes.into_iter().all(|pass| pass)
        && accounted
        && listed
        && guesses
        && refusals
        && signouts
        && lends
        && awaited
        && reinstated
        && resigned
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
