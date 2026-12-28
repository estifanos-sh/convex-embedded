//! `cleared <notes pack> <deployment socket> <dir>`: the `cleared` gate
//! (docs/spec/sync/auth/partitions.yaml, Clear). A signed-in device of the notes demo watches its
//! spaces, answered the deployment's copy, and a draft it alone holds, then clears; the control
//! does not. One `gate` line.
//!
//! The `keyed` gate (docs/spec/sync/sealer.yaml, Asked; docs/spec/storage/end.md, Failed): a
//! sign-in whose first read over a keyring answer fails unlocks its keys as the control does. One
//! `gate` line.

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, KeysState, Sourced};
use std::path::Path;
use std::process::ExitCode;
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const SPACES: u32 = 1;
const DRAFT: u32 = 2;
const TYPED: &str = "typed";

/// Answers the core's token reads and the deployment's socket until neither is asked more, and the
/// keys state the core last reported meanwhile.
fn settle(driven: &mut Driven, socket: &mut Socket) -> Result<Option<KeysState>, String> {
    let mut state = None;
    loop {
        socket.answer(driven)?;
        let reads: Vec<CoreInput<'static>> = std::mem::take(driven.heard.get_or_insert_default())
            .into_iter()
            .filter_map(|effect| match effect {
                CoreEffect::Auth { op, .. } => Some(CoreInput::Token {
                    op,
                    token: Some(super::paired::token("ada")),
                    failure: None,
                }),
                CoreEffect::Keys { report } => {
                    state = Some(report.state);
                    None
                }
                _ => None,
            })
            .collect();
        if reads.is_empty() {
            return Ok(state);
        }
        driven.drive(reads)?;
    }
}

/// What each publication to `watch` from the `from`th showed.
fn shows(driven: &Driven, from: usize, watch: u32) -> Vec<String> {
    driven
        .published
        .iter()
        .flatten()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&watch))
        .map(|publication| match &publication.answer {
            None => "loading".to_owned(),
            Some(CoreAnswer::Returned { value }) => match Value::decode(value) {
                Ok(Value::String(text)) => text,
                Ok(_) => "page".to_owned(),
                Err(error) => error.to_string(),
            },
            Some(_) => "failure".to_owned(),
        })
        .collect()
}

/// A device of `pack` at `dir` signed in to a deployment of its own, the reads it is owed answered
/// only by [`settle`].
fn signing(pack: &str, program: &str, dir: &Path) -> Result<(Driven, Socket, u32), String> {
    let socket = Socket::serving(program, "notes", 1)?;
    let mut driven = Driven::apart(pack, dir)?;
    driven.heard = Some(Vec::new());
    driven.published = Some(Vec::new());
    driven.drive(vec![CoreInput::Observe {
        peers: false,
        keys: true,
        spans: false,
    }])?;
    let arrive = driven.next_call();
    driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: true,
    }])?;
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
    Ok((driven, socket, provider))
}

/// The keys state a device last reports once it signed in, the first `failed` reads the sealer
/// makes over a keyring answer failing.
fn keyed(pack: &str, program: &str, dir: &Path, failed: u32) -> Result<Option<KeysState>, String> {
    *storage::OWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(("answered", failed));
    let (mut driven, mut socket, _) = signing(pack, program, dir)?;
    let state = settle(&mut driven, &mut socket)?;
    let unfailed = storage::OWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .is_some_and(|(_, left)| left > 0);
    if unfailed {
        return Err("no read over a keyring answer failed".to_owned());
    }
    Ok(state)
}

/// What the watches of the spaces and of the draft show after `clear()`, or without it: before the
/// deployment answers again, and once it has.
fn after(
    pack: &str,
    program: &str,
    dir: &Path,
    clear: bool,
) -> Result<[[Vec<String>; 2]; 2], String> {
    let (mut driven, mut socket, provider) = signing(pack, program, dir)?;
    settle(&mut driven, &mut socket)?;
    let page = value::Minted {
        table: "pages",
        bits: [1; 16],
    }
    .text();
    let drafted = Value::Object(Object::from([("page", Value::String(page.clone()))]));
    let typed = Value::Object(Object::from([
        ("page", Value::String(page)),
        ("body", Value::String(TYPED.into())),
    ]));
    let listed = Value::Object(Object::from([(
        "paginationOpts",
        Value::Object(Object::from([
            ("numItems", Value::Float64(10.0)),
            ("cursor", Value::Null),
        ])),
    )]));
    let call = driven.next_call();
    driven.drive(vec![
        CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "local/comments:save", &typed),
        },
        CoreInput::Watch {
            watch: SPACES,
            provider,
            request: request(CallKind::Query, "spaces:list", &listed),
            hosted: true,
        },
        CoreInput::Watch {
            watch: DRAFT,
            provider,
            request: request(CallKind::Query, "local/comments:draft", &drafted),
            hosted: false,
        },
    ])?;
    settle(&mut driven, &mut socket)?;
    let opened = [SPACES, DRAFT].map(|watch| shows(&driven, 0, watch).pop());
    if opened != [Some("page".to_owned()), Some(TYPED.to_owned())] {
        return Err(format!("the watches opened showing {opened:?}"));
    }
    let from = driven.published.as_ref().map_or(0, Vec::len);
    if clear {
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Reset { call }])?;
        let answer = driven.settled(call);
        if !matches!(answer, Some(CoreAnswer::Done)) {
            return Err("the clear did not settle".to_owned());
        }
    }
    let unanswered = [SPACES, DRAFT].map(|watch| shows(&driven, from, watch));
    let from = driven.published.as_ref().map_or(0, Vec::len);
    settle(&mut driven, &mut socket)?;
    Ok([
        unanswered,
        [SPACES, DRAFT].map(|watch| shows(&driven, from, watch)),
    ])
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, program, dir] = args else {
        eprintln!("usage: bench-core scale cleared <notes pack> <deployment socket> <dir>");
        return ExitCode::FAILURE;
    };
    let dir = Path::new(dir);
    let cleared = after(pack, program, &dir.join("cleared"), true);
    let control = after(pack, program, &dir.join("control"), false);
    let pass = cleared.as_ref().is_ok_and(|[unanswered, answered]| {
        let [spaces, draft] =
            [0, 1].map(|at| [unanswered[at].as_slice(), answered[at].as_slice()].concat());
        unanswered[0] == ["loading"]
            && spaces.last().is_some_and(|shown| shown == "page")
            && draft == ["loading", ""]
    }) && control.as_ref().is_ok_and(|shown| {
        shown
            .iter()
            .flatten()
            .flatten()
            .all(|shown| shown != "loading")
    });
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "cleared: a clear leaves no watch showing what it showed",
            "pass": pass,
            "cleared": format!("{cleared:?}"),
            "control": format!("{control:?}"),
        })
    );
    let failed = keyed(pack, program, &dir.join("failed"), 1);
    let sound = keyed(pack, program, &dir.join("sound"), 0);
    let held = matches!(
        (&failed, &sound),
        (Ok(Some(KeysState::Unlocked)), Ok(Some(KeysState::Unlocked)))
    );
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "keyed: a failed read over a keyring answer loses none",
            "pass": held,
            "failed": format!("{failed:?}"),
            "control": format!("{sound:?}"),
        })
    );
    if pass && held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
