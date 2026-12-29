//! `cleared <notes pack> <bench pack> <deployment socket> <dir>`: the `cleared` gate
//! (docs/spec/sync/auth/partitions.yaml, Clear). A signed-in device of the notes demo watches its
//! spaces, answered the deployment's copy, and a draft it alone holds, then clears; the control
//! does not. The draft is a local row, which the clear keeps (docs/spec/patterns.yaml, Own). One
//! `gate` line.
//!
//! The `keyed` gate (docs/spec/sync/sealer.yaml, Asked; docs/spec/storage/end.md, Failed): a
//! sign-in whose first read over a keyring answer fails unlocks its keys as the control does. One
//! `gate` line.
//!
//! The `landed` gate (docs/spec/sync/remote.yaml, Turn; docs/spec/storage/end.md, Failed): a
//! mutation the deployment answers, under a watch it moves, ends as the control does whichever
//! read the driver's store steps make fails once, a watch shown the same answer again showing
//! nothing new. Its cases are a space made under the list of spaces and a page's title, a
//! collaborative field whose push waits on its keys, edited under the page, and the bench
//! application's title another client started, edited under a page whose answers bring none of it,
//! the first alone or every one. The reads are swept by one process a processor, each
//! `swept <notes pack> <bench pack> <deployment socket> <dir> <first> <stride>`:
//! [`storage::UNREAD`] is one a process. One `gate` line.
//!
//! The `said: sender` gate (docs/spec/sync/keys.yaml, Withheld; docs/spec/sync/remote.yaml, Turn):
//! a write sealed under a sender record the device has just drawn settles once the deployment
//! answered all it was asked, the frames of a round handed to one turn and no further input
//! following. One `gate` line.
//!
//! The `reached` gate (docs/spec/runtime/dispatch.yaml, Readers): one local write that none of W
//! watches reads, each shown the deployment's copy and learned, examines none of them, at W = 10
//! and 100. One `gate` line.

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, KeysState, Sourced, TickEvent};
use std::cell::RefCell;
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};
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
pub(super) fn settle(driven: &mut Driven, socket: &mut Socket) -> Result<Vec<CoreEffect>, String> {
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

/// Each mutation the core told its host it settled among `told`.
fn settlements(told: &[CoreEffect]) -> Vec<String> {
    told.iter()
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
        .collect()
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
pub(super) fn signing(
    pack: &str,
    (program, application): (&str, &str),
    dir: &Path,
) -> Result<(Driven, Socket, u32), String> {
    let socket = Socket::serving(program, application, 1)?;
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
    let (mut driven, mut socket, _) = signing(pack, (program, "notes"), dir)?;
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
    let (mut driven, mut socket, provider) = signing(pack, (program, "notes"), dir)?;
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

/// `frame`, its page answers bringing no held text while `bare` lasts
/// (docs/spec/sync/pages.yaml, Brought).
fn textless(frame: CoreInput<'static>, bare: &mut usize) -> Result<CoreInput<'static>, String> {
    let (socket, text) = match frame {
        CoreInput::Frame { socket, text } => (socket, text),
        other => return Ok(other),
    };
    let mut message: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let mut bared = false;
    for modification in message["modifications"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if let Some(value) = modification["value"].as_object_mut()
            && *bare > 0
            && value.remove("texts").is_some()
        {
            *bare -= 1;
            bared = true;
        }
    }
    let text = if bared {
        message.to_string().into()
    } else {
        text
    };
    Ok(CoreInput::Frame { socket, text })
}

/// `inputs` driven to quiet on a signed-in device, the deployment's frames arriving one a turn as a
/// socket delivers them, so `watch` shows the write pending before it shows it answered, the first
/// `bare` page answers that bring a held text arriving without it, and the `unread`th read of the
/// driver's store steps from the first turn failing once. Answers how `call` was answered and
/// settled, what `watch` showed and how often the mutation frame holding `push` went, and whether
/// that read never came.
fn drove(
    (driven, socket): (&mut Driven, &mut Socket),
    inputs: Vec<CoreInput<'static>>,
    (call, push): (u32, &str),
    (watch, read): (u32, fn(Option<&CoreAnswer>) -> String),
    (unread, mut bare): (Option<u64>, usize),
) -> Result<(String, bool), String> {
    socket.heard = Some(Vec::new());
    let from = driven.published.as_ref().map_or(0, Vec::len);
    STEPS.with_borrow_mut(|(held, _)| *held = unread.map(|n| (n, 1)));
    let drove = driven.drive(inputs).and_then(|()| {
        loop {
            let frames = socket.answering_late(driven, &|asked| asked == "query")?;
            if frames.is_empty() {
                break settle(driven, socket);
            }
            for frame in frames {
                driven.drive(vec![textless(frame, &mut bare)?])?;
            }
        }
    });
    let unfired = STEPS.with_borrow_mut(|(held, _)| held.take()).is_some();
    let settled = settlements(&drove?);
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
                .is_ok_and(|frame| frame["type"] == "Mutation" && frame.to_string().contains(push))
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
    let (mut driven, mut socket, provider) = signing(pack, (program, "notes"), dir)?;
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
        (unread, 0),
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
    let (mut driven, mut socket, provider) = signing(pack, (program, "notes"), dir)?;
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
        (unread, 0),
    )
}

/// The title a `guarded:read` answer shows, or how else it answered.
fn plain(answer: Option<&CoreAnswer>) -> String {
    let Some(CoreAnswer::Returned { value }) = answer else {
        return format!("{answer:?}");
    };
    format!(
        "{:?}",
        Value::decode(value).map(|note| note.get("plain").cloned())
    )
}

/// How `notes:retitleOpen` under a watch of `guarded:read` ends, of a title another client started
/// and the device holds no chunk of (docs/spec/sync/driver.yaml, Heard).
fn started(
    pack: &str,
    program: &str,
    dir: &Path,
    push: &str,
    (unread, bare): (Option<u64>, usize),
) -> Result<(String, bool), String> {
    let (mut driven, mut socket, provider) = signing(pack, (program, "bench"), dir)?;
    settle(&mut driven, &mut socket)?;
    let id = returned(
        (&mut driven, &mut socket),
        "guarded:create",
        &Value::Object(Object::new()),
    )?;
    let held = socket.rows("notes")?;
    let [row] = held.as_slice() else {
        return Err(format!("notes holds {} rows", held.len()));
    };
    socket.write(
        "notes:setRun",
        &serde_json::json!({"id": row["_id"], "plain": "theirs", "run": row["run"]}),
    )?;
    let got = Value::Object(Object::from([("id", id.clone())]));
    driven.drive(vec![CoreInput::Watch {
        watch: PAGE,
        provider,
        request: request(CallKind::Query, "guarded:read", &got),
        hosted: true,
    }])?;
    settle(&mut driven, &mut socket)?;
    let edit = Value::Object(Object::from([
        ("id", id),
        ("title", Value::String("mine".into())),
    ]));
    let call = driven.next_call();
    let inputs = vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "notes:retitleOpen", &edit),
    }];
    drove(
        (&mut driven, &mut socket),
        inputs,
        (call, push),
        (PAGE, plain),
        (unread, bare),
    )
}

/// The page asked again brings the text, and the write is keyed on it.
fn reasked(
    pack: &str,
    program: &str,
    dir: &Path,
    unread: Option<u64>,
) -> Result<(String, bool), String> {
    started(pack, program, dir, "notes:retitleOpen", (unread, 1))
}

/// No page brings the text, and the write is refused, which the deployment hears in the writer's
/// record of it (docs/spec/fields/log.yaml, Unshown).
fn unshown(
    pack: &str,
    program: &str,
    dir: &Path,
    unread: Option<u64>,
) -> Result<(String, bool), String> {
    started(pack, program, dir, r#""refused":[{"#, (unread, usize::MAX))
}

type Case = fn(&str, &str, &Path, Option<u64>) -> Result<(String, bool), String>;

/// Each case of the `landed` gate: its name, itself, the pack it runs and what its control shows.
fn cases([notes, bench]: [&str; 2]) -> [(&str, Case, &str, &str); 4] {
    [
        (
            "created",
            created,
            notes,
            "shows [\"[(\\\"made\\\", false)]\", \"[(\\\"made\\\", true)]\"], pushed 1,",
        ),
        (
            "retitled",
            retitled,
            notes,
            "shows [\"Some(String(\\\"a\\\"))\", \"Some(String(\\\"ab\\\"))\"], pushed 1,",
        ),
        (
            "reasked",
            reasked,
            bench,
            "settled [\"notes:retitleOpen Applied None rows 1\"], shows [\"Ok(Some(String(\\\"mine\\\")))\"], pushed 1,",
        ),
        (
            "unshown",
            unshown,
            bench,
            "settled [\"notes:retitleOpen Rejected Some(\\\"EMBEDDED_REJECTED\\\") rows 1\"], shows [\"Ok(Some(String(\\\"mine\\\")))\"], pushed 1,",
        ),
    ]
}

/// One share of the sweep: for each case, how it ended with the `first`th read failed and each
/// `stride`th after, up to the first that never came.
type Share = [Vec<Result<String, String>>; 4];

/// `swept`: prints the [`Share`] of `first` and `stride`.
pub(super) fn share(args: &[String]) -> ExitCode {
    let [notes, bench, program, dir, first, stride] = args else {
        eprintln!(
            "usage: bench-core scale swept <notes pack> <bench pack> <deployment socket> <dir> \
             <first> <stride>"
        );
        return ExitCode::FAILURE;
    };
    let (Ok(first), Ok(stride)) = (first.parse::<u64>(), stride.parse::<usize>()) else {
        eprintln!("swept: {first} and {stride} are not two counts");
        return ExitCode::FAILURE;
    };
    storage::PHASES.get_or_init(|| (entered, left));
    let share: Share = cases([notes, bench]).map(|(name, case, pack, _)| {
        (first..)
            .step_by(stride)
            .map_while(|n| {
                let at = Path::new(dir).join(format!("{name}-{n}"));
                super::device::entropy_reset();
                let ran = case(pack, program, &at, Some(n));
                #[expect(clippy::unused_result_ok, reason = "a harness's scratch store")]
                std::fs::remove_dir_all(&at).ok();
                match ran {
                    Ok((_, true)) => None,
                    Ok((outcome, false)) => Some(Ok(outcome)),
                    Err(error) => Some(Err(error)),
                }
            })
            .collect()
    });
    println!("{}", serde_json::json!(share));
    ExitCode::SUCCESS
}

/// What a share that answered nothing stands for: each case's first read it owed, failed with why.
fn lost(why: &str) -> Share {
    std::array::from_fn(|_| vec![Err(why.to_owned())])
}

/// Every [`Share`], each swept by a process of its own, one a processor of this machine.
#[expect(
    clippy::needless_collect,
    reason = "every share is spawned before one is waited on, and every one waited on before one \
              is judged: one left running outlives its scratch store, where no read ends its sweep"
)]
fn shares([notes, bench]: [&str; 2], program: &str, dir: &Path) -> std::io::Result<Vec<Share>> {
    let harness = std::env::current_exe()?;
    let stride = std::thread::available_parallelism()?.get();
    let spawned: Vec<_> = (0..stride)
        .map(|first| {
            Command::new(&harness)
                .args(["scale", "swept", notes, bench, program])
                .arg(dir)
                .args([first.to_string(), stride.to_string()])
                .stdout(Stdio::piped())
                .spawn()
        })
        .collect();
    let ran: Vec<_> = spawned
        .into_iter()
        .map(|spawned| spawned.and_then(Child::wait_with_output))
        .collect();
    Ok(ran
        .into_iter()
        .enumerate()
        .map(|(first, ran)| {
            ran.map_err(|error| error.to_string())
                .and_then(|ran| {
                    serde_json::from_slice(&ran.stdout)
                        .map_err(|error| format!("{}: {error}", ran.status))
                })
                .unwrap_or_else(|why| lost(&format!("share {first} of {stride}, {why}")))
        })
        .collect())
}

/// The `landed` gate's line: whether every failed read of each case ends as its control does.
fn swept(packs: [&str; 2], program: &str, dir: &Path) -> bool {
    storage::PHASES.get_or_init(|| (entered, left));
    let shares = shares(packs, program, dir)
        .unwrap_or_else(|error| vec![lost(&format!("no share: {error}"))]);
    let mut pass = true;
    let mut swept = Vec::new();
    let mut differ = Vec::new();
    let mut controls = Vec::new();
    for (at, (name, case, pack, soundly)) in cases(packs).into_iter().enumerate() {
        let control = case(pack, program, &dir.join(name), None).map(|(outcome, _)| outcome);
        pass &= control.as_ref().is_ok_and(|outcome| {
            outcome.starts_with("answer returned") && outcome.contains(soundly)
        });
        let outcomes = (0..)
            .zip(shares.iter().cycle())
            .map_while(|(n, share)| share[at].get(n / shares.len()));
        let mut ran = 0;
        for (n, outcome) in outcomes.enumerate() {
            if *outcome != control {
                differ.push(format!("{name} n={n} {outcome:?}"));
            }
            ran = n + 1;
        }
        swept.push(format!("{name} {ran}"));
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

/// What settled once the deployment answered all it was asked: `spaces:create` of a private space,
/// and `pages:create` in it before that was sent, its title sealed under the sender record the
/// device draws for the space.
fn sender(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut driven, mut socket, _) = signing(pack, (program, "notes"), dir)?;
    settle(&mut driven, &mut socket)?;
    let private = Value::Object(Object::from([
        ("kind", Value::String("private".into())),
        ("name", Value::String("made".into())),
    ]));
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "spaces:create", &private),
    }])?;
    let Some(CoreAnswer::Returned { value }) = driven.settled(call) else {
        return Err("no space was made".to_owned());
    };
    let page = Value::Object(Object::from([
        (
            "space",
            Value::decode(&value).map_err(|error| error.to_string())?,
        ),
        ("parent", Value::Null),
        ("after", Value::Null),
        ("title", Value::String("a".into())),
    ]));
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "pages:create", &page),
    }])?;
    Ok(settlements(&settle(&mut driven, &mut socket)?))
}

/// The watches one local write that none reads examines, on a device holding `idle` watches of the
/// lists of spaces, each a query of its own.
fn examined(pack: &str, program: &str, dir: &Path, idle: u32) -> Result<u64, String> {
    let (mut driven, mut socket, provider) = signing(pack, (program, "notes"), dir)?;
    settle(&mut driven, &mut socket)?;
    let watches = (1..=idle)
        .map(|watch| {
            let listed = Value::Object(Object::from([(
                "paginationOpts",
                Value::Object(Object::from([
                    ("numItems", Value::Float64(f64::from(watch))),
                    ("cursor", Value::Null),
                ])),
            )]));
            CoreInput::Watch {
                watch,
                provider,
                request: request(CallKind::Query, "spaces:list", &listed),
                hosted: true,
            }
        })
        .collect();
    driven.drive(watches)?;
    settle(&mut driven, &mut socket)?;
    if let Some(watch) = (1..=idle).find(|watch| {
        shows(&driven, 0, *watch)
            .pop()
            .is_none_or(|shown| shown != "page")
    }) {
        return Err(format!("watch {watch} shows no page"));
    }
    let page = value::Minted {
        table: "pages",
        bits: [1; 16],
    }
    .text();
    let typed = Value::Object(Object::from([
        ("page", Value::String(page)),
        ("body", Value::String(TYPED.into())),
    ]));
    let before = driven.core.examined();
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "local/comments:save", &typed),
    }])?;
    let answer = driven.settled(call);
    if !matches!(answer, Some(CoreAnswer::Returned { .. })) {
        return Err(format!("the write ended {answer:?}"));
    }
    Ok(driven.core.examined() - before)
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, bench, program, dir] = args else {
        eprintln!(
            "usage: bench-core scale cleared <notes pack> <bench pack> <deployment socket> <dir>"
        );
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
            && draft == ["loading", TYPED]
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
            "gate": "cleared: a clear leaves no watch showing what it emptied, and a local row stands",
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
    let sealed = sender(pack, program, &dir.join("sender"));
    let said = sealed.as_ref().is_ok_and(|settled| {
        settled
            .iter()
            .any(|each| each.starts_with("pages:create Applied"))
    });
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "said: sender: a write waiting on a sender record is sent once it is answered",
            "pass": said,
            "settled": format!("{sealed:?}"),
        })
    );
    let idle =
        [10, 100].map(|idle| examined(pack, program, &dir.join(format!("idle-{idle}")), idle));
    let quiet = idle.iter().all(|examined| matches!(examined, Ok(0)));
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "reached: a write no watch reads examines none",
            "pass": quiet,
            "examined": format!("{idle:?}"),
        })
    );
    let landed = swept([pack, bench], program, dir);
    if pass && held && said && quiet && landed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
