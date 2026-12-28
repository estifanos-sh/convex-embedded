//! `cleared <notes pack> <deployment socket> <dir>`: the `cleared` gate
//! (docs/spec/sync/auth/partitions.yaml, Clear). A signed-in device of the notes demo watches its
//! spaces, answered the deployment's copy, and a draft it alone holds, then clears; the control
//! does not. One `gate` line.
//!
//! The `keyed` gate (docs/spec/sync/sealer.yaml, Asked; docs/spec/storage/end.md, Failed): a
//! sign-in whose first read over a keyring answer fails unlocks its keys as the control does. One
//! `gate` line.
//!
//! The `landed` gate (docs/spec/sync/remote.yaml, Turn; docs/spec/storage/end.md, Failed): a
//! mutation the deployment answers, under a watch it moves, ends as the control does whichever
//! read the driver's store steps make fails once, a watch shown the same answer again showing
//! nothing new. Its cases are a space made under the list of spaces and a page's title, a
//! collaborative field whose push waits on its keys, edited under the page. One `gate` line.

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, KeysState, Sourced, TickEvent};
use std::cell::RefCell;
use std::path::Path;
use std::process::ExitCode;
use value::{Object, Value};

use super::device::{Driven, WALL_MS, request};
use super::heavy::Socket;

const SPACES: u32 = 1;
const DRAFT: u32 = 2;
const PAGE: u32 = 3;
const TYPED: &str = "typed";

/// The read to fail while no store step of the driver's is open, and which of the open phases is
/// the step that put it in [`storage::UNREAD`].
type Steps = (Option<(u64, u64)>, Vec<bool>);

thread_local! {
    static STEPS: RefCell<Steps> = RefCell::default();
}

/// Moves the read to fail into the store's hook, or back out of it.
fn swap(held: &mut Option<(u64, u64)>) {
    std::mem::swap(
        held,
        &mut storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
}

fn entered(phase: &'static str) {
    STEPS.with_borrow_mut(|(held, open)| {
        let outer = phase == "driver step" && !open.contains(&true);
        if outer {
            swap(held);
        }
        open.push(outer);
    });
}

fn left() {
    STEPS.with_borrow_mut(|(held, open)| {
        if open.pop() == Some(true) {
            swap(held);
        }
    });
}

/// Answers the core's token reads and the deployment's socket until neither is asked more, and
/// what else the core told its host meanwhile.
fn settle(driven: &mut Driven, socket: &mut Socket) -> Result<Vec<CoreEffect>, String> {
    let mut told = Vec::new();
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
                effect => {
                    told.push(effect);
                    None
                }
            })
            .collect();
        if reads.is_empty() {
            return Ok(told);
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
    let state = settle(&mut driven, &mut socket)?
        .into_iter()
        .rev()
        .find_map(|effect| match effect {
            CoreEffect::Keys { report } => Some(report.state),
            _ => None,
        });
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

/// The names of the spaces a page of `spaces:list` shows, each with whether its row is the
/// deployment's rather than the pending write's, or how else it answered.
fn named(answer: Option<&CoreAnswer>) -> String {
    let Some(CoreAnswer::Returned { value }) = answer else {
        return format!("{answer:?}");
    };
    let Ok(Value::Object(page)) = Value::decode(value) else {
        return "no page".to_owned();
    };
    let Some(Value::Array(rows)) = page.get("page") else {
        return "no rows".to_owned();
    };
    let mut names: Vec<(&str, bool)> = rows
        .iter()
        .filter_map(|row| match row {
            Value::Object(entry) => match entry.get("name")? {
                Value::Object(name) => match name.get("_creationTime")? {
                    Value::Float64(made) => Some((name.get("name")?.as_str()?, *made < WALL_MS)),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .collect();
    names.sort_unstable();
    format!("{names:?}")
}

/// `inputs` driven to quiet on a signed-in device, the deployment's frames arriving one a turn as a
/// socket delivers them, so `watch` shows the write pending before it shows it answered, and the
/// `unread`th read of the driver's store steps from the first turn failing once. Answers how `call`,
/// the mutation `path`, was answered and settled, what `watch` showed and how often it was pushed,
/// and whether that read never came.
fn drove(
    (driven, socket): (&mut Driven, &mut Socket),
    inputs: Vec<CoreInput<'static>>,
    (call, path): (u32, &str),
    (watch, read): (u32, fn(Option<&CoreAnswer>) -> String),
    unread: Option<u64>,
) -> Result<(String, bool), String> {
    socket.heard = Some(Vec::new());
    let from = driven.published.as_ref().map_or(0, Vec::len);
    STEPS.with_borrow_mut(|(held, _)| *held = unread.map(|n| (n, 1)));
    let drove = driven
        .drive(inputs)
        .and_then(|()| socket.answering_late(driven, &|asked| asked == "query"))
        .and_then(|frames| {
            frames
                .into_iter()
                .try_for_each(|frame| driven.drive(vec![frame]))
        })
        .and_then(|()| settle(driven, socket));
    let unfired = STEPS.with_borrow_mut(|(held, _)| held.take()).is_some();
    let told = drove?;
    let settled: Vec<String> = told
        .iter()
        .filter_map(|effect| match effect {
            CoreEffect::Tick { tick } => Some(&tick.events),
            _ => None,
        })
        .flatten()
        .filter_map(|event| match event {
            TickEvent::Settlement { settlement } => Some(format!(
                "{} {:?} {:?} rows {}",
                settlement.function_name, settlement.outcome, settlement.code, settlement.rows
            )),
            _ => None,
        })
        .collect();
    let answer = match driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => "returned".to_owned(),
        other => format!("{other:?}"),
    };
    let mut answers: Vec<Option<&CoreAnswer>> = driven
        .published
        .iter()
        .flatten()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&watch))
        .map(|publication| publication.answer.as_ref())
        .collect();
    answers.dedup();
    let shown: Vec<String> = answers.into_iter().map(read).collect();
    let pushed = socket
        .heard
        .iter()
        .flatten()
        .filter(|frame| {
            serde_json::from_str::<serde_json::Value>(frame)
                .is_ok_and(|frame| frame["type"] == "Mutation" && frame.to_string().contains(path))
        })
        .count();
    Ok((
        format!(
            "answer {answer}, settled {settled:?}, shows {shown:?}, pushed {pushed}, ended {}",
            driven.ended,
        ),
        unfired,
    ))
}

/// How `spaces:create` under a watch of `spaces:list` ends.
fn created(
    pack: &str,
    program: &str,
    dir: &Path,
    unread: Option<u64>,
) -> Result<(String, bool), String> {
    let (mut driven, mut socket, provider) = signing(pack, program, dir)?;
    settle(&mut driven, &mut socket)?;
    let listed = Value::Object(Object::from([(
        "paginationOpts",
        Value::Object(Object::from([
            ("numItems", Value::Float64(10.0)),
            ("cursor", Value::Null),
        ])),
    )]));
    let made = Value::Object(Object::from([
        ("kind", Value::String("shared".into())),
        ("name", Value::String("made".into())),
    ]));
    let call = driven.next_call();
    let inputs = vec![
        CoreInput::Watch {
            watch: SPACES,
            provider,
            request: request(CallKind::Query, "spaces:list", &listed),
            hosted: true,
        },
        CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "spaces:create", &made),
        },
    ];
    drove(
        (&mut driven, &mut socket),
        inputs,
        (call, "spaces:create"),
        (SPACES, named),
        unread,
    )
}

/// What the mutation `path` returns, once the deployment answered it.
fn returned(
    (driven, socket): (&mut Driven, &mut Socket),
    path: &str,
    args: &Value,
) -> Result<Value, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, path, args),
    }])?;
    let answer = driven.settled(call);
    settle(driven, socket)?;
    match answer {
        Some(CoreAnswer::Returned { value }) => {
            Value::decode(&value).map_err(|error| error.to_string())
        }
        other => Err(format!("{path}: {other:?}")),
    }
}

/// The title a `pages:get` answer shows, or how else it answered.
fn titled(answer: Option<&CoreAnswer>) -> String {
    let Some(CoreAnswer::Returned { value }) = answer else {
        return format!("{answer:?}");
    };
    match Value::decode(value) {
        Ok(Value::Object(got)) => format!(
            "{:?}",
            got.get("page")
                .and_then(Value::as_object)
                .and_then(|page| page.get("title"))
        ),
        other => format!("{other:?}"),
    }
}

/// How `pages:editTitle` under a watch of the page it edits ends.
fn retitled(
    pack: &str,
    program: &str,
    dir: &Path,
    unread: Option<u64>,
) -> Result<(String, bool), String> {
    let (mut driven, mut socket, provider) = signing(pack, program, dir)?;
    settle(&mut driven, &mut socket)?;
    let shared = Value::Object(Object::from([
        ("kind", Value::String("shared".into())),
        ("name", Value::String("made".into())),
    ]));
    let space = returned((&mut driven, &mut socket), "spaces:create", &shared)?;
    let page = Value::Object(Object::from([
        ("space", space.clone()),
        ("parent", Value::Null),
        ("after", Value::Null),
        ("title", Value::String("a".into())),
    ]));
    let id = returned((&mut driven, &mut socket), "pages:create", &page)?;
    let got = Value::Object(Object::from([("id", id.clone())]));
    driven.drive(vec![CoreInput::Watch {
        watch: PAGE,
        provider,
        request: request(CallKind::Query, "pages:get", &got),
        hosted: true,
    }])?;
    settle(&mut driven, &mut socket)?;
    let edit = Value::Object(Object::from([
        ("space", space),
        ("id", id),
        ("title", Value::String("ab".into())),
        ("base", Value::String("a".into())),
    ]));
    let call = driven.next_call();
    let inputs = vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "pages:editTitle", &edit),
    }];
    drove(
        (&mut driven, &mut socket),
        inputs,
        (call, "pages:editTitle"),
        (PAGE, titled),
        unread,
    )
}

type Case = fn(&str, &str, &Path, Option<u64>) -> Result<(String, bool), String>;

/// The `landed` gate's line: whether every failed read of each case ends as its control does.
fn swept(pack: &str, program: &str, dir: &Path) -> bool {
    storage::PHASES.get_or_init(|| (entered, left));
    let cases: [(&str, Case, &str); 2] = [
        (
            "created",
            created,
            "shows [\"[(\\\"made\\\", false)]\", \"[(\\\"made\\\", true)]\"], pushed 1,",
        ),
        (
            "retitled",
            retitled,
            "shows [\"Some(String(\\\"a\\\"))\", \"Some(String(\\\"ab\\\"))\"], pushed 1,",
        ),
    ];
    let mut pass = true;
    let mut swept = Vec::new();
    let mut differ = Vec::new();
    let mut controls = Vec::new();
    for (name, case, soundly) in cases {
        let control = case(pack, program, &dir.join(name), None).map(|(outcome, _)| outcome);
        pass &= control.as_ref().is_ok_and(|outcome| {
            outcome.starts_with("answer returned") && outcome.contains(soundly)
        });
        for n in 0.. {
            let at = dir.join(format!("{name}-{n}"));
            let ran = case(pack, program, &at, Some(n));
            #[expect(clippy::unused_result_ok, reason = "a harness's scratch store")]
            std::fs::remove_dir_all(&at).ok();
            let outcome = match ran {
                Ok((_, true)) => {
                    swept.push(format!("{name} {n}"));
                    break;
                }
                Ok((outcome, false)) => Ok(outcome),
                Err(error) => Err(error),
            };
            if outcome != control {
                differ.push(format!("{name} n={n} {outcome:?}"));
            }
        }
        controls.push(format!("{name} {control:?}"));
    }
    pass &= differ.is_empty();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "landed: a failed read in any store step of the driver loses nothing",
            "pass": pass,
            "swept": swept,
            "differ": differ,
            "control": controls,
        })
    );
    pass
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
    let landed = swept(pack, program, dir);
    if pass && held && landed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
