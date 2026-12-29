//! `created <notes pack> <deployment socket> <dir>`: a signed-in device watches the notes demo's
//! queries under the id its own mutation returned, before and after the deployment answers that
//! mutation (docs/spec/queries/watches.yaml, `OwnWrites`; docs/spec/storage/ids.md, Behind). One
//! `gate` line a case, red where a watch is handed a failure while its write stands.

use binding::{CallKind, CoreAnswer, CoreInput};
use std::path::Path;
use std::process::ExitCode;
use value::{Object, Value};

use super::cleared::{settle, signing};
use super::device::{Driven, request};
use super::heavy::Socket;

#[derive(Clone, Copy)]
enum Order {
    /// The push is not delivered until the watches have answered.
    Unanswered,
    /// As `Unanswered`, and the deployment then refuses the push.
    Refused,
    /// Nothing held: the query set change is answered before the mutation it was sent beside, and
    /// each frame then arrives in a turn of its own, as a socket delivers them.
    AtOnce,
    /// The deployment committed the push and its response is not delivered yet.
    Committed,
    /// Settled before anything is watched.
    Answered,
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    Minted,
    Hosted,
}

pub(super) struct World {
    pub(super) driven: Driven,
    pub(super) socket: Socket,
    pub(super) provider: u32,
}

pub(super) fn object<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Object(Object::from(entries))
}

pub(super) fn paginated() -> Value {
    object([("numItems", Value::Float64(10.0)), ("cursor", Value::Null)])
}

pub(super) fn said(answer: Option<&CoreAnswer>) -> String {
    match answer {
        None => "loading".to_owned(),
        Some(CoreAnswer::Returned { value }) => match Value::decode(value) {
            Ok(Value::Null) => "null".to_owned(),
            Ok(value) => match value.get("page") {
                Some(Value::Array(rows)) => format!("{} rows", rows.len()),
                _ => "value".to_owned(),
            },
            Err(error) => error.to_string(),
        },
        Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => format!(
            "FAILURE {} {:?}",
            failure.message.lines().next().unwrap_or(""),
            failure.data
        ),
        Some(other) => format!("{other:?}"),
    }
}

impl World {
    pub(super) fn open(pack: &str, program: &str, dir: &Path) -> Result<Self, String> {
        let (mut driven, mut socket, provider) = signing(pack, (program, "notes"), dir)?;
        settle(&mut driven, &mut socket)?;
        Ok(Self {
            driven,
            socket,
            provider,
        })
    }

    pub(super) fn call(&mut self, name: &str, args: &Value) -> Result<String, String> {
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, name, args),
        }])?;
        match self.driven.settled(call) {
            Some(CoreAnswer::Returned { value }) => match Value::decode(&value) {
                Ok(Value::String(id)) => Ok(id),
                Ok(Value::Null) => Ok(String::new()),
                other => Err(format!("{name} returned {other:?}")),
            },
            other => Err(format!("{name} answered {other:?}")),
        }
    }

    pub(super) fn watch(&mut self, queries: &[(&str, Value)]) -> Result<(), String> {
        let inputs = (1..)
            .zip(queries)
            .map(|(watch, (name, args))| CoreInput::Watch {
                watch,
                provider: self.provider,
                request: request(CallKind::Query, name, args),
                hosted: true,
            })
            .collect();
        self.driven.drive(inputs)
    }

    /// What each watch was handed from the `from`th publication on, repeats dropped.
    pub(super) fn shown(&self, queries: &[(&str, Value)], from: usize) -> String {
        (1u32..)
            .zip(queries)
            .map(|(watch, (name, _))| {
                let mut answers: Vec<String> = self
                    .driven
                    .published
                    .iter()
                    .flatten()
                    .skip(from)
                    .filter(|publication| publication.subscribers.contains(&watch))
                    .map(|publication| said(publication.answer.as_ref()))
                    .collect();
                answers.dedup();
                format!("{name} {answers:?}")
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn published(&self) -> usize {
        self.driven.published.as_ref().map_or(0, Vec::len)
    }
}

/// The queries the demo subscribes under the id of a space or a page it just made.
fn queries(table: &str, id: &str) -> Vec<(&'static str, Value)> {
    let id = || Value::String(id.into());
    if table == "spaces" {
        vec![
            ("spaces:get", object([("id", id())])),
            (
                "pages:list",
                object([("space", id()), ("paginationOpts", paginated())]),
            ),
        ]
    } else {
        vec![
            ("pages:get", object([("id", id())])),
            (
                "pages:blocks",
                object([
                    ("id", id()),
                    ("parent", Value::Null),
                    ("paginationOpts", paginated()),
                ]),
            ),
        ]
    }
}

/// What the watches showed while the write stood unanswered, and what they showed afterwards.
fn case(
    pack: &str,
    (program, dir): (&str, &Path),
    table: &str,
    (order, by): (Order, By),
) -> Result<(String, String), String> {
    let mut world = World::open(pack, program, dir)?;
    let space = object([
        ("kind", Value::String("shared".into())),
        ("name", Value::String("made".into())),
    ]);
    if matches!(order, Order::Refused) {
        world.socket.fail(Some("spaces:create"))?;
    }
    let mut minted = world.call("spaces:create", &space)?;
    if table == "pages" {
        settle(&mut world.driven, &mut world.socket)?;
        minted = world.call(
            "pages:create",
            &object([
                ("space", Value::String(minted)),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(String::new())),
            ]),
        )?;
    }
    let withheld = |frame: &serde_json::Value| frame["type"] == "Mutation";
    let mut kept = Vec::new();
    match order {
        Order::Unanswered | Order::Refused => {
            world.socket.answering(&mut world.driven, &withheld)?;
        }
        Order::Committed => {
            kept = world
                .socket
                .answering_late(&mut world.driven, &|kind| kind != "query")?;
        }
        Order::Answered => {
            settle(&mut world.driven, &mut world.socket)?;
        }
        Order::AtOnce => {}
    }
    let id = if by == By::Hosted {
        let rows = world.socket.rows(table)?;
        rows.last()
            .and_then(|row| row["_id"].as_str())
            .ok_or("the deployment holds no row")?
            .to_owned()
    } else {
        minted
    };
    let watched = queries(table, &id);
    world.watch(&watched)?;
    match order {
        Order::Unanswered | Order::Refused => {
            world.socket.answering(&mut world.driven, &withheld)?;
        }
        Order::AtOnce => loop {
            let frames = world
                .socket
                .answering_late(&mut world.driven, &|kind| kind == "query")?;
            if frames.is_empty() {
                break;
            }
            for frame in frames {
                world.driven.drive(vec![frame])?;
            }
        },
        Order::Committed | Order::Answered => {
            settle(&mut world.driven, &mut world.socket)?;
        }
    }
    let first = world.shown(&watched, 0);
    let from = world.published();
    // A push the socket never delivered goes again on the next connection.
    if matches!(order, Order::Unanswered | Order::Refused) {
        world
            .driven
            .drive(vec![CoreInput::Network { online: false }])?;
        world
            .driven
            .drive(vec![CoreInput::Network { online: true }])?;
    }
    if !kept.is_empty() {
        world.driven.drive(kept)?;
    }
    for _ in 0..2 {
        settle(&mut world.driven, &mut world.socket)?;
        world.socket.moved(&mut world.driven)?;
    }
    let then = world.shown(&watched, from);
    let rows = world.socket.rows(table)?.len();
    Ok((
        format!("asked {id}: {first}"),
        format!("{then}; deployment holds {rows} {table}"),
    ))
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, program, dir] = args else {
        eprintln!("usage: bench-core scale created <notes pack> <deployment socket> <dir>");
        return ExitCode::FAILURE;
    };
    let dir = Path::new(dir);
    let mut held = true;
    for (at, (gate, table, order)) in [
        (
            "minted, unanswered then answered",
            "spaces",
            (Order::Unanswered, By::Minted),
        ),
        (
            "minted, unanswered then refused",
            "spaces",
            (Order::Refused, By::Minted),
        ),
        (
            "minted, watched at once",
            "spaces",
            (Order::AtOnce, By::Minted),
        ),
        ("minted, answered", "spaces", (Order::Answered, By::Minted)),
        (
            "hosted, committed, response unanswered",
            "spaces",
            (Order::Committed, By::Hosted),
        ),
        ("hosted, answered", "spaces", (Order::Answered, By::Hosted)),
        (
            "minted page, watched at once",
            "pages",
            (Order::AtOnce, By::Minted),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let found = case(pack, (program, &dir.join(at.to_string())), table, order);
        // A refused write no longer stands once the deployment answered it, so only what the
        // watches showed before that is judged.
        let blank = |shown: &str| shown.contains("FAILURE") || shown.contains("\"null\"");
        let pass = found.as_ref().is_ok_and(|(first, then)| {
            !blank(first) && (matches!(order.0, Order::Refused) || !blank(then))
        });
        held &= pass;
        println!(
            "gate {}",
            serde_json::json!({ "gate": format!("created: {gate}"), "pass": pass, "found": format!("{found:?}") })
        );
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
