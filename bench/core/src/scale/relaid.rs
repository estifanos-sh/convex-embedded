//! `relaid <notes pack> <pack without spaces:create> <dir>`: the `relaid` gate
//! (docs/spec/fields/sealed.yaml, Relaid). A device of the notes demo lays `spaces:create` before
//! its account is read, installs a pack, and is then answered the read: the second pack lacks the
//! function, and the control installs the first pack again. One `gate` line.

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
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "relaid: a stand-in stays where the installed pack lacks the function",
            "pass": pass,
            "swapped": format!("{swapped:?}"),
            "control": format!("{control:?}"),
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
