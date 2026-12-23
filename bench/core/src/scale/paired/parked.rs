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

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Stand};
use value::Value;

use super::{Driven, Peer, World, again, object, request, token};

const RUN: &str = "parked";
const LATER: &str = "parked-later";
const REPAID: &str = "vaults:repay";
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
        let flag = "notes:flag";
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
        && awaited
        && reinstated
        && resigned
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
