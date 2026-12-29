//! `relaid <notes pack> <pack without spaces:create> <dir>`: the `relaid` gate, what an install
//! leaves of work the pack before it began. A device of the notes demo lays `spaces:create` before
//! its account is read, installs a pack, and is then answered the read: the second pack lacks the
//! function, and the control installs the first pack again (docs/spec/fields/sealed.yaml, Relaid).
//! An action in flight ends where an install replaces or drops its pack, and a replicated
//! mutation, one it waits on or one waiting on its own, waits for the next one
//! (docs/spec/runtime/kernel.yaml, Awaited). One `gate` line a case.

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Sourced, Stand};
use std::path::Path;
use std::process::ExitCode;
use value::{Object, Value};

use super::device::{Driven, placing, request};

const FUNCTION: &str = "spaces:create";
/// The function's sealed argument.
const SEALED: &str = "name";
const TYPED: &str = "typed before sign-in";

/// The mark the outbox holds as the call's sealed argument, and whether a read has named the
/// call's account.
fn kept(driven: &Driven) -> Result<(Value, bool), String> {
    let mut found = Err(format!("the outbox holds no {FUNCTION}"));
    driven
        .core
        .outbox_calls(&mut |queued| {
            if let Value::Object(args) = &queued.args
                && queued.path == FUNCTION
            {
                found = storage::marks(args)
                    .into_iter()
                    .find(|(name, _)| name == SEALED)
                    .map(|(_, laid)| (laid, matches!(queued.gated, Some(Some(_)))))
                    .ok_or_else(|| {
                        format!("{SEALED} is stored with no mark: {:?}", args.get(SEALED))
                    });
            }
        })
        .map_err(|error| error.to_string())?;
    found
}

/// What a device over `pack` keeps of the call once `installed` replaced its pack and its
/// account was read.
fn relaid(pack: &str, installed: &str, dir: &Path) -> Result<Value, String> {
    let mut driven = Driven::apart(pack, dir)?;
    driven.heard = Some(Vec::new());
    let arrive = driven.next_call();
    driven.drive(vec![
        CoreInput::Network { online: false },
        CoreInput::Arrive {
            call: arrive,
            hosted: true,
        },
    ])?;
    let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
        return Err("no provider arrived".to_owned());
    };
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Auth {
        call,
        provider,
        source: Sourced::Opening,
        fresh: true,
    }])?;
    let mut args = Object::new();
    args.insert("kind", Value::String("private".into()));
    args.insert(SEALED, Value::String(TYPED.into()));
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand: Stand::Provider { provider },
            ..request(CallKind::Mutation, FUNCTION, &Value::Object(args))
        },
    }])?;
    let (laid, named) = kept(&driven)?;
    if laid != Value::Null || named {
        return Err(format!(
            "laid before the account read as {laid:?}, not a stand-in"
        ));
    }
    let placed = placing(installed, None, &dir.join("installed"))?;
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Stop { call }])?;
    if let Some(failure) = driven.install(placed.root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let reads: Vec<CoreInput<'static>> = driven
        .heard
        .iter()
        .flatten()
        .filter_map(|effect| match effect {
            CoreEffect::Auth { op, .. } => Some(CoreInput::Token {
                op: *op,
                token: Some(super::paired::token("ada")),
                failure: None,
            }),
            _ => None,
        })
        .collect();
    driven.drive(reads)?;
    let (laid, named) = kept(&driven)?;
    if !named {
        return Err("the account read named no account on the laid call".to_owned());
    }
    Ok(laid)
}

/// How `call`, an action whose pack is gone, was answered.
fn lost(driven: &mut Driven, call: u32) -> (bool, String) {
    let answer = driven.settled(call);
    let indeterminate = matches!(&answer, Some(CoreAnswer::Failed { failure })
        if failure.code.as_deref() == Some("EMBEDDED_COMMIT_INDETERMINATE"));
    (indeterminate, format!("{answer:?}"))
}

/// A call of the action `name`, left in flight.
fn started(driven: &mut Driven, name: &str, args: Object) -> Result<u32, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Action, name, &Value::Object(args)),
    }])?;
    match driven.settled(call) {
        None => Ok(call),
        answered => Err(format!("{name} answered at once: {answered:?}")),
    }
}

/// How many mutations the outbox holds.
fn queued(driven: &Driven) -> Result<usize, String> {
    let mut queued = 0;
    driven
        .core
        .outbox_calls(&mut |_| queued += 1)
        .map_err(|error| error.to_string())?;
    Ok(queued)
}

/// Whether the outbox holds one mutation and the core still holds its call.
fn waiting(driven: &Driven) -> Result<bool, String> {
    let mut ids = Vec::new();
    driven
        .core
        .outbox_calls(&mut |queued| ids.push(queued.id))
        .map_err(|error| error.to_string())?;
    Ok(matches!(ids.as_slice(), [id] if driven.core.waits_on(id).is_some()))
}

/// An action asleep on a device that stopped replicating, its pack installed again.
fn replaced(pack: &str, dir: &Path) -> Result<(bool, String), String> {
    let mut driven = Driven::apart(pack, &dir.join("replaced"))?;
    driven.replicate(false)?;
    let asleep = Object::from([("ms", Value::Float64(3_600_000.0))]);
    let action = started(&mut driven, "local/linear:sleeper", asleep)?;
    let placed = placing(pack, None, &dir.join("again"))?;
    if let Some(failure) = driven.install(placed.root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    Ok(lost(&mut driven, action))
}

/// An action waiting on a replicated mutation that names rows only the deployment can map, when
/// an install moves the store to the pack `other` and is refused, its hashes not the ones
/// replication runs with: what became of the action, and whether the mutation waits on while no
/// pack serves and runs under the next one, which lacks its function and so refuses it.
fn refused(pack: &str, other: &str, dir: &Path) -> Result<[(bool, String); 2], String> {
    let mut driven = Driven::apart(pack, &dir.join("refused"))?;
    let repay = Object::from([
        (
            "secret",
            Value::String("j570e1r70w3ge1r70w3ge1r70w3gekrr".into()),
        ),
        (
            "vault",
            Value::String("j570j289144gj289144gj289144gjvs8".into()),
        ),
        ("run", Value::String("relaid".into())),
        ("salary", Value::Float64(1.0)),
    ]);
    let action = started(&mut driven, "local/spreads:repay", repay)?;
    let parked = waiting(&driven)?;
    let dropping = placing(other, None, &dir.join("other"))?;
    let failure = driven
        .install(dropping.root, None, Vec::new())?
        .map(|failure| failure.code);
    let (ended, answer) = lost(&mut driven, action);
    driven.replicate(false)?;
    let without = waiting(&driven)?;
    let next = placing(other, None, &dir.join("next"))?;
    if let Some(failure) = driven.install(next.root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let left = queued(&driven)?;
    let refused = failure == Some(Some("EMBEDDED_DEFINITION".to_owned()));
    Ok([
        (refused && ended, format!("install {failure:?}, {answer}")),
        (
            parked && without && left == 0,
            format!("parked {parked}, held with no pack {without}, {left} queued after the next"),
        ),
    ])
}

/// A replicated mutation waiting on rows only the deployment can map, when an install moves the
/// store to the pack `other` and is refused: whether it waits on, unanswered, once replication
/// stops and judges it again with no pack.
fn unpacked(pack: &str, other: &str, dir: &Path) -> Result<(bool, String), String> {
    let mut driven = Driven::apart(pack, &dir.join("unpacked"))?;
    let pay = Object::from([
        ("owner", Value::String("alice".into())),
        ("salary", Value::Float64(1.0)),
    ]);
    let mut args = Object::from([
        (
            "secret",
            Value::String("j570e1r70w3ge1r70w3ge1r70w3gekrr".into()),
        ),
        (
            "vault",
            Value::String("j570j289144gj289144gj289144gjvs8".into()),
        ),
        ("run", Value::String("unpacked".into())),
    ]);
    args.insert("pay", Value::Object(pay));
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "vaults:repay", &Value::Object(args)),
    }])?;
    let parked = driven.settled(call).is_none() && waiting(&driven)?;
    let dropping = placing(other, None, &dir.join("dropping"))?;
    if driven.install(dropping.root, None, Vec::new())?.is_none() {
        return Err("the install was not refused".to_owned());
    }
    driven.replicate(false)?;
    let answer = driven.settled(call);
    let held = waiting(&driven)?;
    Ok((
        parked && answer.is_none() && held,
        format!("parked {parked}, answered {answer:?}, held with no pack {held}"),
    ))
}

/// An action in flight, and a mutation waiting on rows only the deployment can map, when the core
/// closes with no `Close` asked: how each was answered. The mutation's answer shows that an answer
/// settled inside the close can be read.
fn closed(pack: &str, dir: &Path) -> Result<(bool, String), String> {
    let mut driven = Driven::apart(pack, &dir.join("closed"))?;
    let pay = Object::from([
        ("owner", Value::String("alice".into())),
        ("salary", Value::Float64(1.0)),
    ]);
    let mut args = Object::from([
        (
            "secret",
            Value::String("j570e1r70w3ge1r70w3ge1r70w3gekrr".into()),
        ),
        (
            "vault",
            Value::String("j570j289144gj289144gj289144gjvs8".into()),
        ),
        ("run", Value::String("closed".into())),
    ]);
    args.insert("pay", Value::Object(pay));
    let mutation = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call: mutation,
        request: request(CallKind::Mutation, "vaults:repay", &Value::Object(args)),
    }])?;
    let asleep = Object::from([("ms", Value::Float64(3_600_000.0))]);
    let action = started(&mut driven, "local/linear:sleeper", asleep)?;
    let at = super::device::now(driven.step + 1);
    driven.core.close(at).map_err(|error| error.to_string())?;
    driven.drive(Vec::new())?;
    let waited = driven.settled(mutation);
    let (ended, answer) = lost(&mut driven, action);
    Ok((
        waited.is_some() && ended && driven.settled(action).is_none(),
        format!("mutation {waited:?}, action {answer}"),
    ))
}

fn gate(gate: &str, (pass, found): (bool, String)) -> bool {
    println!(
        "gate {}",
        serde_json::json!({ "gate": gate, "pass": pass, "found": found })
    );
    pass
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let [whole, without, dir] = args else {
        eprintln!("usage: bench-core scale relaid <notes pack> <pack without {FUNCTION}> <dir>");
        return ExitCode::FAILURE;
    };
    let dir = Path::new(dir);
    let swapped = relaid(whole, without, &dir.join("swapped"));
    let control = relaid(whole, whole, &dir.join("control"));
    let pass = swapped == Ok(Value::Null)
        && control
            .as_ref()
            .is_ok_and(|laid| storage::typed(laid.clone()) == Some(Value::String(TYPED.into())));
    let pass = gate(
        "relaid: a stand-in stays where the installed pack lacks the function",
        (pass, format!("swapped {swapped:?}, control {control:?}")),
    );
    let replaced = replaced(without, dir).unwrap_or_else(|error| (false, error));
    let [ended, held] = refused(without, whole, dir)
        .unwrap_or_else(|error| [(false, error.clone()), (false, error)]);
    let unpacked = unpacked(without, whole, dir).unwrap_or_else(|error| (false, error));
    let closed = closed(without, dir).unwrap_or_else(|error| (false, error));
    let pass = [
        (
            "relaid: an action in flight is told where the core closes",
            closed,
        ),
        (
            "relaid: an action in flight ends where an install replaces its pack",
            replaced,
        ),
        (
            "relaid: an action in flight ends where a refused install drops its pack",
            ended,
        ),
        (
            "relaid: a mutation an action waits on waits out a dropped pack",
            held,
        ),
        (
            "relaid: a waiting mutation waits out a dropped pack",
            unpacked,
        ),
    ]
    .into_iter()
    .fold(pass, |pass, (name, found)| gate(name, found) && pass);
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
