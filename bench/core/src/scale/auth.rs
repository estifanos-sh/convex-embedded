//! `auth <pack> [dir]`: what one `setAuth` costs the core (docs/spec/runtime/kernel.yaml, Admitted). A
//! client's provider, its source set and `n` watches open as it, sets a new source whose token
//! names no one, as the store's signed-out identity does: counted are the inputs the host hands the
//! core (the set and each token read's answer), the effects the core answers with by kind, the
//! publications, and the allocations, until the core idles. Each watch publishes loading once and
//! then its answer, on every host alike; the host restarts none. A first source set after the
//! watches opened makes them again as the provider, the same two publications each.
//!
//! `A3`: calls blocked on `p` providers' tokens, `n` in all and a constant few on the provider
//! the event names: a token arriving for it and a provider retiring each judge again only the
//! calls waiting on it, never the others.
//!
//! `A4`: one turn admits `n` providers each holding one waiting call, made in the reverse of the
//! providers' order: the calls judged grow with `n`, and the calls run in the order they arrived.
//!
//! `A6`: a query waiting on a provider's token and a mutation made after it, waiting for the
//! device slot, both judged in one turn that admits the provider and answers the slot: the
//! calls run in the order they arrived.
//!
//! `A5`: `n` calls made as one provider whose token names Alice wait on it beside `n` live
//! providers naming other accounts; the provider is then cleared, or its token replaced with
//! Bob's: the live providers the core examines rehoming, ending or unbinding those calls grow with
//! `n`, never with `n` per call.
//!
//! `A7`: `n` calls waiting for a provider naming Alice and `n` waiting for the device slot: a
//! token naming Carol for another provider, and that provider retiring, each visit only the calls
//! waiting on it or its account, never the others.
//!
//! `A2`: `n` and `10n` replicating clients attach in turn, each arriving and setting its source
//! in its own inputs: the providers the core examines judging the session's holder and admitting
//! them, and the allocations, grow with `n`, never with `n` per attach.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Reply, Stand};

use super::device::{Driven, now, request, watch_args};
use crate::HEAP;

#[derive(Default)]
struct Switched {
    inputs: u64,
    effects: BTreeMap<&'static str, u64>,
    blocks: u64,
    settled: Vec<(u32, CoreAnswer)>,
}

const fn kind(effect: &CoreEffect) -> &'static str {
    match effect {
        CoreEffect::Settle { .. } => "settle",
        CoreEffect::Publish { .. } => "publish",
        CoreEffect::Auth { .. } => "auth",
        CoreEffect::Identity { .. } => "identity",
        CoreEffect::Holder { .. } => "holder",
        CoreEffect::Moved { .. } => "moved",
        CoreEffect::Status { .. } => "status",
        CoreEffect::Tick { .. } => "tick",
        _ => "other",
    }
}

/// Runs the core with `inputs` until it idles, answering each token read with no token, and
/// counting what crossed.
fn run(driven: &mut Driven, mut inputs: Vec<CoreInput>) -> Result<Switched, String> {
    let mut switched = Switched::default();
    let (usage, ran) = HEAP.measure(|| {
        for _ in 0..10_000 {
            driven.step += 1;
            switched.inputs += inputs.len() as u64;
            let reply = driven
                .core
                .run(now(driven.step), std::mem::take(&mut inputs));
            let busy = Reply::decode(&reply, &mut |input| {
                let busy = input.bool()?;
                if input.bool()? {
                    input.f64()?;
                }
                while !input.rest().is_empty() {
                    let effect = CoreEffect::decode(input)?;
                    *switched.effects.entry(kind(&effect)).or_default() += 1;
                    match effect {
                        CoreEffect::Auth { op, .. } => inputs.push(CoreInput::Token {
                            op,
                            token: None,
                            failure: None,
                        }),
                        CoreEffect::Settle { call, answer } => {
                            switched.settled.push((call, answer));
                        }
                        _ => {}
                    }
                }
                Ok(busy)
            })
            .map_err(|failure| failure.message)?;
            if !busy && inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    });
    ran?;
    switched.blocks = usage.blocks;
    Ok(switched)
}

/// The provider a client of the core arrived with, and the allocations its arrival took.
fn arrive(driven: &mut Driven, hosted: bool) -> Result<(u32, u64), String> {
    let call = driven.next_call();
    let ran = run(driven, vec![CoreInput::Arrive { call, hosted }])?;
    let blocks = ran.blocks;
    ran.settled
        .into_iter()
        .find_map(|(settled, answer)| match answer {
            CoreAnswer::Provider { provider } if settled == call => Some((provider, blocks)),
            _ => None,
        })
        .ok_or_else(|| "arrive numbered no provider".to_owned())
}

fn set(driven: &mut Driven, provider: u32) -> Result<Switched, String> {
    let call = driven.next_call();
    run(
        driven,
        vec![CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        }],
    )
}

/// `n` replicating clients attach one after another, each in its own inputs: it arrives and sets
/// its source. Answers the providers the core examined and the allocations, over all `n`.
fn attach(pack: &str, dir: &Path, n: u32) -> Result<(u64, u64), String> {
    let mut driven = Driven::open(pack, &dir.join(format!("attach-{n}")))?;
    let visits = driven.core.claimant_visits();
    let mut blocks = 0;
    for _ in 0..n {
        let (provider, arrived) = arrive(&mut driven, true)?;
        blocks += arrived + set(&mut driven, provider)?.blocks;
    }
    Ok((driven.core.claimant_visits() - visits, blocks))
}

/// The providers calls wait on, and the calls waiting on each of the others than the first.
const PROVIDERS: u32 = 10;
/// The calls waiting on each provider an event names.
const AFFECTED: u32 = 10;

/// What one event cost the core: the calls it judged again.
struct Rejudged {
    visits: u64,
}

/// `total` calls blocked on `PROVIDERS` providers whose tokens are unanswered, `AFFECTED` of them
/// on each of the first two and the rest spread over the others; then a null token read again
/// settles the first, and then the second retires.
fn recheck(pack: &str, dir: &Path, total: u32) -> Result<(Rejudged, Rejudged), String> {
    let mut driven = Driven::open(pack, &dir.join(format!("recheck-{total}")))?;
    let mut ops = BTreeMap::new();
    let mut providers = Vec::new();
    for _ in 0..PROVIDERS {
        let (provider, _) = arrive(&mut driven, false)?;
        providers.push(provider);
        let call = driven.next_call();
        let input = CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        };
        for (op, owner) in held(&mut driven, vec![input])? {
            ops.insert(owner, op);
        }
    }
    let others = u64::from(total - 2 * AFFECTED) / u64::from(PROVIDERS - 2);
    let mut calls = Vec::new();
    for (at, provider) in providers.iter().enumerate() {
        let count = if at < 2 { u64::from(AFFECTED) } else { others };
        for _ in 0..count {
            let call = driven.next_call();
            let mut asked = request(
                CallKind::Query,
                "watch:window",
                &watch_args("a", &[("lo", 0.0), ("hi", 20.0)]),
            );
            asked.stand = Stand::Provider {
                provider: *provider,
            };
            calls.push(CoreInput::Call {
                call,
                request: asked,
            });
        }
    }
    held(&mut driven, calls)?;
    let event = |driven: &mut Driven, input: CoreInput<'static>| {
        let visits = driven.core.call_visits();
        driven.drive(vec![input]).map(|()| Rejudged {
            visits: driven.core.call_visits() - visits,
        })
    };
    let refresh = held(
        &mut driven,
        vec![CoreInput::Token {
            op: ops[&providers[0]],
            token: None,
            failure: None,
        }],
    )?;
    let (op, _) = *refresh
        .first()
        .ok_or("a null token was not read again with a forced refresh")?;
    let token = event(
        &mut driven,
        CoreInput::Token {
            op,
            token: None,
            failure: None,
        },
    )?;
    let retired = event(
        &mut driven,
        CoreInput::Retire {
            provider: providers[1],
        },
    )?;
    Ok((token, retired))
}

/// What one turn admitting many providers cost the core.
struct Admitted {
    visits: u64,
    unordered: u64,
}

/// `total` providers with unanswered tokens, one call waiting on each, made in the reverse of the
/// order the providers arrived; then every token reads null twice in one turn, so the turn admits
/// each provider signed out (docs/spec/runtime/kernel.yaml, Admitted, Gated).
fn admits(pack: &str, dir: &Path, total: u32) -> Result<Admitted, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("admits-{total}")))?;
    let mut providers = Vec::new();
    let mut sets = Vec::new();
    for _ in 0..total {
        let (provider, _) = arrive(&mut driven, false)?;
        providers.push(provider);
        let call = driven.next_call();
        sets.push(CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        });
    }
    let ops = held(&mut driven, sets)?;
    let mut calls = Vec::new();
    for provider in providers.iter().rev() {
        let call = driven.next_call();
        let mut asked = request(
            CallKind::Query,
            "watch:window",
            &watch_args("a", &[("lo", 0.0), ("hi", 20.0)]),
        );
        asked.stand = Stand::Provider {
            provider: *provider,
        };
        calls.push(CoreInput::Call {
            call,
            request: asked,
        });
    }
    held(&mut driven, calls)?;
    let nulls = |ops: Vec<(u32, u32)>| {
        ops.into_iter()
            .map(|(op, _)| CoreInput::Token {
                op,
                token: None,
                failure: None,
            })
            .collect::<Vec<_>>()
    };
    let refreshed = held(&mut driven, nulls(ops))?;
    let (visits, unordered) = (driven.core.call_visits(), driven.core.unordered());
    run(&mut driven, nulls(refreshed))?;
    Ok(Admitted {
        visits: driven.core.call_visits() - visits,
        unordered: driven.core.unordered() - unordered,
    })
}

fn admissions(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (small, large) = (admits(pack, dir, n)?, admits(pack, dir, 10 * n)?);
    Ok(super::linear(
        "A4",
        "admits calls judged",
        "calls judged as one turn admits n providers",
        u64::from(n),
        small.visits,
        large.visits,
    ) & super::none(
        "A4",
        "admits unordered",
        "calls served behind a later arrival",
        u64::from(n),
        small.unordered,
        large.unordered,
    ))
}

/// A query made as a provider whose token is unanswered waits on it, and a mutation made after it
/// waits for the device slot its store has not read; then one turn admits the provider signed
/// out and answers the slot (docs/spec/runtime/kernel.yaml, Loaded, Slotted, Gated): the calls
/// that turn served behind a later arrival.
fn ordered(pack: &str, dir: &Path) -> Result<u64, String> {
    let mut driven = Driven::unslotted(pack, &dir.join("ordered"))?;
    let slot = driven
        .peered
        .take()
        .unwrap_or_default()
        .into_iter()
        .find_map(|effect| match effect {
            CoreEffect::Slot { op, .. } => Some(op),
            _ => None,
        })
        .ok_or("the core read no device slot")?;
    let (provider, _) = arrive(&mut driven, false)?;
    let call = driven.next_call();
    let reads = held(
        &mut driven,
        vec![CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        }],
    )?;
    let (query, mutation) = (driven.next_call(), driven.next_call());
    let mut asked = request(
        CallKind::Query,
        "watch:window",
        &watch_args("a", &[("lo", 0.0), ("hi", 20.0)]),
    );
    asked.stand = Stand::Provider { provider };
    held(
        &mut driven,
        vec![
            CoreInput::Call {
                call: query,
                request: asked,
            },
            CoreInput::Call {
                call: mutation,
                request: request(
                    CallKind::Mutation,
                    "notes:create",
                    &value::Value::Object(value::Object::new()),
                ),
            },
        ],
    )?;
    let nulls = |reads: Vec<(u32, u32)>| {
        reads
            .into_iter()
            .map(|(op, _)| CoreInput::Token {
                op,
                token: None,
                failure: None,
            })
            .collect::<Vec<_>>()
    };
    let mut turn = nulls(held(&mut driven, nulls(reads))?);
    turn.push(CoreInput::Slotted {
        op: slot,
        secret: None,
        failure: None,
        marker: true,
    });
    let unordered = driven.core.unordered();
    driven.drive(turn)?;
    driven
        .settled(mutation)
        .ok_or("the mutation never settled")?;
    Ok(driven.core.unordered() - unordered)
}

fn orders(pack: &str, dir: &Path) -> Result<bool, String> {
    let unordered = ordered(pack, dir)?;
    Ok(super::none(
        "A6",
        "orders unordered",
        "calls served behind a later arrival as one turn admits one and lands another",
        1,
        unordered,
        unordered,
    ))
}

/// `total` calls made as a provider whose token names Alice wait on it, beside `total` live
/// providers each naming its own account; then that provider's source is cleared, or set again
/// and its token names Bob: the live providers the core examined in that event
/// (docs/spec/runtime/kernel.yaml, Gated).
fn rehomes(pack: &str, dir: &Path, total: u32, cleared: bool) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("rehomes-{total}-{cleared}")))?;
    let (alice, _) = arrive(&mut driven, true)?;
    let mut sets = Vec::new();
    for provider in std::iter::once(alice).chain(
        (0..total)
            .map(|_| arrive(&mut driven, true).map(|(provider, _)| provider))
            .collect::<Result<Vec<_>, _>>()?,
    ) {
        let call = driven.next_call();
        sets.push(CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        });
    }
    let named = |reads: Vec<(u32, u32)>, user: &dyn Fn(u32) -> String| {
        reads
            .into_iter()
            .map(|(op, provider)| CoreInput::Token {
                op,
                token: Some(super::paired::token(&user(provider))),
                failure: None,
            })
            .collect::<Vec<_>>()
    };
    let reads = held(&mut driven, sets)?;
    held(
        &mut driven,
        named(reads, &|provider| {
            if provider == alice {
                "alice".to_owned()
            } else {
                format!("user{provider}")
            }
        }),
    )?;
    let mut calls = Vec::new();
    for _ in 0..total {
        let call = driven.next_call();
        let mut asked = request(
            CallKind::Mutation,
            "notes:create",
            &value::Value::Object(value::Object::new()),
        );
        asked.stand = Stand::Provider { provider: alice };
        calls.push(CoreInput::Call {
            call,
            request: asked,
        });
    }
    held(&mut driven, calls)?;
    let before = driven.core.providers_examined();
    let call = driven.next_call();
    let reads = held(
        &mut driven,
        vec![CoreInput::Auth {
            call,
            provider: alice,
            source: !cleared,
            fresh: true,
        }],
    )?;
    if !cleared {
        held(&mut driven, named(reads, &|_| "bob".to_owned()))?;
    }
    Ok(driven.core.providers_examined() - before)
}

/// `total` mutations made as a provider whose token names Alice, its token then naming Bob so they
/// wait for a provider naming Alice, beside `total` mutations waiting for the device slot its
/// store has not read; then another provider's token names Carol, and that provider retires: the
/// waiting calls the core visited in each event (docs/spec/runtime/kernel.yaml, Gated, Loaded).
fn untouched(pack: &str, dir: &Path, total: u32) -> Result<(Rejudged, Rejudged), String> {
    let mut driven = Driven::unslotted(pack, &dir.join(format!("untouched-{total}")))?;
    let (alice, _) = arrive(&mut driven, true)?;
    let (carol, _) = arrive(&mut driven, true)?;
    let mut sets = Vec::new();
    for provider in [alice, carol] {
        let call = driven.next_call();
        sets.push(CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        });
    }
    let reads = held(&mut driven, sets)?;
    let named = |op: u32, user: &str| CoreInput::Token {
        op,
        token: Some(super::paired::token(user)),
        failure: None,
    };
    let read = |provider: u32| {
        reads
            .iter()
            .find_map(|(op, of)| (*of == provider).then_some(*op))
            .ok_or("a provider's token was never read")
    };
    let carols = read(carol)?;
    held(&mut driven, vec![named(read(alice)?, "alice")])?;
    let mut calls = Vec::new();
    for at in 0..2 * total {
        let call = driven.next_call();
        let mut asked = request(
            CallKind::Mutation,
            "notes:create",
            &value::Value::Object(value::Object::new()),
        );
        if at < total {
            asked.stand = Stand::Provider { provider: alice };
        }
        calls.push(CoreInput::Call {
            call,
            request: asked,
        });
    }
    held(&mut driven, calls)?;
    let call = driven.next_call();
    let reads = held(
        &mut driven,
        vec![CoreInput::Auth {
            call,
            provider: alice,
            source: true,
            fresh: true,
        }],
    )?;
    held(
        &mut driven,
        reads.into_iter().map(|(op, _)| named(op, "bob")).collect(),
    )?;
    let event = |driven: &mut Driven, input: CoreInput<'static>| {
        let visits = driven.core.call_visits();
        held(driven, vec![input]).map(|_| Rejudged {
            visits: driven.core.call_visits() - visits,
        })
    };
    let token = event(&mut driven, named(carols, "carol"))?;
    let retired = event(&mut driven, CoreInput::Retire { provider: carol })?;
    Ok((token, retired))
}

fn untouching(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (small, large) = (untouched(pack, dir, n)?, untouched(pack, dir, 10 * n)?);
    let mut passed = true;
    for (event, at, at_m) in [
        ("token arrives", &small.0, &large.0),
        ("provider retires", &small.1, &large.1),
    ] {
        passed &= super::flat(
            "A7",
            &format!("untouched {event} calls visited"),
            "waiting calls visited, none waiting on the provider or its account",
            u64::from(n),
            at.visits,
            at_m.visits,
        );
    }
    Ok(passed)
}

fn rehoming(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 100;
    let mut held = true;
    for (cleared, row) in [(true, "rehomes cleared"), (false, "rehomes replaced")] {
        let (small, large) = (
            rehomes(pack, dir, n, cleared)?,
            rehomes(pack, dir, 10 * n, cleared)?,
        );
        held &= super::linear(
            "A5",
            row,
            "live providers examined as a provider's calls bound to its account move",
            u64::from(n),
            small,
            large,
        );
    }
    Ok(held)
}

/// Hands the core `inputs` and runs it until it idles, answering no token read: the reads' ops,
/// by the provider they read for.
fn held(driven: &mut Driven, mut inputs: Vec<CoreInput>) -> Result<Vec<(u32, u32)>, String> {
    let mut reads = Vec::new();
    for _ in 0..10_000 {
        driven.step += 1;
        let reply = driven
            .core
            .run(now(driven.step), std::mem::take(&mut inputs));
        let busy = Reply::decode(&reply, &mut |input| {
            let busy = input.bool()?;
            if input.bool()? {
                input.f64()?;
            }
            while !input.rest().is_empty() {
                if let CoreEffect::Auth { op, provider, .. } = CoreEffect::decode(input)? {
                    reads.push((op, provider));
                }
            }
            Ok(busy)
        })
        .map_err(|failure| failure.message)?;
        if !busy {
            return Ok(reads);
        }
    }
    Err("the core never idled".to_owned())
}

fn rechecks(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (small, large) = (recheck(pack, dir, n)?, recheck(pack, dir, 10 * n)?);
    let mut passed = true;
    for (event, at, at_m) in [
        ("token arrives", &small.0, &large.0),
        ("provider retires", &small.1, &large.1),
    ] {
        passed &= super::flat(
            "A3",
            &format!("recheck {event} calls judged"),
            &format!("calls judged again, {AFFECTED} waiting on the provider"),
            u64::from(n),
            at.visits,
            at_m.visits,
        );
    }
    Ok(passed)
}

fn laws(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 100;
    let ((visits, blocks), (visits_m, blocks_m)) =
        (attach(pack, dir, n)?, attach(pack, dir, 10 * n)?);
    let attached = super::linear(
        "A2",
        "attaches visits",
        "providers examined over n attaches",
        u64::from(n),
        visits,
        visits_m,
    ) & super::linear(
        "A2",
        "attaches allocations",
        "allocations over n attaches",
        u64::from(n),
        blocks,
        blocks_m,
    );
    Ok(attached
        & rechecks(pack, dir)?
        & admissions(pack, dir)?
        & orders(pack, dir)?
        & rehoming(pack, dir)?
        & untouching(pack, dir)?)
}

/// `auth <pack> [dir]`: the auth switch counts alone.
pub(crate) fn auth(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale auth <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("auth-scale"),
        std::path::PathBuf::from,
    );
    let measured = laws(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("auth: {error}");
            ExitCode::FAILURE
        }
    }
}
