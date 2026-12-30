//! `unsent <notes pack> <bench pack> <deployment socket> <dir>`: the `unsent` gate (docs/spec/patterns.yaml,
//! Settled; docs/spec/queries.yaml, Shown). A signed-in device of the bench application writes out
//! of reach, its process ends, and the next one watches the list the write is in. One `gate` line
//! a case, red where the list is shown without the write; the controls hold what a list and a
//! count show, and the store work a watch of a list with nothing unsent makes.

use binding::{CoreAnswer, CoreEffect, CoreInput, Sourced};
use std::path::Path;
use std::process::ExitCode;
use value::Value;

use super::cleared::signing;
use super::created::{World, object, paginated};

const LIST: &str = "owned:mine";
const PAGE: &str = "owned:minePage";
const COUNT: &str = "owned:count";
const RUN: &str = "p";

#[derive(Clone, Copy, PartialEq)]
enum End {
    Closed,
    Crashed,
}

/// What the deployment has not answered yet.
type Withheld<'a> = &'a dyn Fn(&serde_json::Value) -> bool;

const fn nothing(_: &serde_json::Value) -> bool {
    false
}

fn pushes(frame: &serde_json::Value) -> bool {
    frame["type"] == "Mutation"
}

fn asked(name: &'static str, run: &str) -> (&'static str, Value) {
    let run = ("run", Value::String(run.into()));
    if name == PAGE {
        (name, object([run, ("paginationOpts", paginated())]))
    } else {
        (name, object([run]))
    }
}

fn row(n: f64) -> Value {
    object([("run", Value::String(RUN.into())), ("n", Value::Float64(n))])
}

/// A list's rows by their `n`, a count as its number.
fn spelled(answer: Option<&CoreAnswer>) -> String {
    let Some(CoreAnswer::Returned { value }) = answer else {
        return answer.map_or_else(|| "loading".to_owned(), |other| format!("{other:?}"));
    };
    let value = match Value::decode(value) {
        Ok(value) => value,
        Err(error) => return error.to_string(),
    };
    let rows = match &value {
        Value::Array(rows) => rows,
        other => match other.get("page") {
            Some(Value::Array(rows)) => rows,
            _ => return format!("{other:?}"),
        },
    };
    let rows: Vec<String> = rows
        .iter()
        .map(|row| match row.get("n") {
            Some(Value::Float64(n)) => format!("n={n}"),
            _ => format!("{row:?}"),
        })
        .collect();
    format!("[{}]", rows.join(","))
}

impl World {
    /// A device signed in as `ada` and reached.
    fn reached(pack: &str, program: &str, dir: &Path) -> Result<Self, String> {
        let (driven, socket, provider) = signing(pack, (program, "bench"), dir)?;
        let mut world = Self {
            driven,
            socket,
            provider,
        };
        world.quiet("ada", &nothing)?;
        Ok(world)
    }

    /// Answers the deployment's socket, but the frames `withheld` picks, and every token read with
    /// `user`'s token, until neither is asked more.
    fn quiet(&mut self, user: &str, withheld: Withheld<'_>) -> Result<(), String> {
        loop {
            self.socket.answering(&mut self.driven, withheld)?;
            let reads: Vec<CoreInput<'static>> =
                std::mem::take(self.driven.heard.get_or_insert_default())
                    .into_iter()
                    .filter_map(|effect| match effect {
                        CoreEffect::Auth { op, .. } => Some(CoreInput::Token {
                            op,
                            token: Some(super::paired::token(user)),
                            failure: None,
                        }),
                        _ => None,
                    })
                    .collect();
            if reads.is_empty() {
                return Ok(());
            }
            self.driven.drive(reads)?;
        }
    }

    fn network(&mut self, online: bool) -> Result<(), String> {
        self.driven.drive(vec![CoreInput::Network { online }])?;
        self.quiet("ada", &nothing)
    }

    fn auth(&mut self, source: Sourced, user: &str, withheld: Withheld<'_>) -> Result<(), String> {
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Auth {
            call,
            provider: self.provider,
            source,
            fresh: true,
        }])?;
        self.quiet(user, withheld)
    }

    fn write(&mut self, name: &str, args: &Value) -> Result<(), String> {
        self.call(name, args)?;
        self.quiet("ada", &nothing)
    }

    /// Watches `queries` as watches 1 onwards and answers what the deployment hears of them.
    fn follows(&mut self, queries: &[(&str, Value)], withheld: Withheld<'_>) -> Result<(), String> {
        self.watch(queries)?;
        self.quiet("ada", withheld)
    }

    /// What `watch` was handed from the `from`th publication on, repeats dropped.
    fn told(&self, watch: u32, from: usize) -> Vec<String> {
        let mut told: Vec<String> = self
            .driven
            .published
            .iter()
            .flatten()
            .skip(from)
            .filter(|publication| publication.subscribers.contains(&watch))
            .map(|publication| spelled(publication.answer.as_ref()))
            .filter(|answer| answer != "loading")
            .collect();
        told.dedup();
        told
    }

    fn publications(&self) -> usize {
        self.driven.published.as_ref().map_or(0, Vec::len)
    }

    /// The process ends, the next opens the store with the deployment in reach or out of it, and
    /// its app signs `ada` in under a provider of its own.
    fn restarted(self, end: End, online: bool, withheld: Withheld<'_>) -> Result<Self, String> {
        let Self {
            mut driven,
            socket,
            provider: _,
        } = self;
        match end {
            End::Closed => driven.relaunch_between(false, &|_| Ok(()))?,
            End::Crashed => driven = driven.relaunch_crashed(false)?,
        }
        driven.keychain()?;
        driven.drive(vec![CoreInput::Network { online }])?;
        driven.replicate(true)?;
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Arrive { call, hosted: true }])?;
        let Some(CoreAnswer::Provider { provider }) = driven.settled(call) else {
            return Err("no provider arrived".to_owned());
        };
        let mut world = Self {
            driven,
            socket,
            provider,
        };
        world.auth(Sourced::Opening, "ada", withheld)?;
        Ok(world)
    }
}

/// A device that watched `queries` in reach, then added row 1 of the watched run out of reach.
fn wrote(
    pack: &str,
    (program, dir): (&str, &Path),
    queries: &[(&str, Value)],
) -> Result<World, String> {
    let mut world = World::reached(pack, program, dir)?;
    world.follows(queries, &nothing)?;
    world.network(false)?;
    world.write("owned:add", &row(1.0))?;
    Ok(world)
}

/// What a case found, and whether it holds.
type Found = Result<(bool, String), String>;

/// Whether `told` shows exactly `rows` and nothing before it.
fn exactly(told: &[String], rows: &str) -> (bool, String) {
    (told == [rows], format!("{told:?}"))
}

fn restart(pack: &str, at: (&str, &Path), name: &'static str, end: End) -> Found {
    let queries = [asked(name, RUN)];
    let world = wrote(pack, at, &queries)?;
    let shown = world.told(1, 0);
    let mut world = world.restarted(end, false, &nothing)?;
    world.follows(&queries, &nothing)?;
    let (pass, told) = exactly(&world.told(1, 0), "[n=1]");
    Ok((pass, format!("before {shown:?}, after {told}")))
}

fn listed(pack: &str, at: (&str, &Path)) -> Found {
    restart(pack, at, LIST, End::Closed)
}

fn crashed(pack: &str, at: (&str, &Path)) -> Found {
    restart(pack, at, LIST, End::Crashed)
}

fn paged(pack: &str, at: (&str, &Path)) -> Found {
    restart(pack, at, PAGE, End::Closed)
}

fn switched(pack: &str, at: (&str, &Path)) -> Found {
    let queries = [asked(LIST, RUN)];
    let mut world = wrote(pack, at, &queries)?.restarted(End::Closed, false, &nothing)?;
    world.auth(Sourced::Again, "bob", &nothing)?;
    world.auth(Sourced::Again, "ada", &nothing)?;
    world.follows(&queries, &nothing)?;
    Ok(exactly(&world.told(1, 0), "[n=1]"))
}

fn patched(pack: &str, (program, dir): (&str, &Path)) -> Found {
    let mut world = World::reached(pack, program, dir)?;
    let other = object([
        ("run", Value::String("q".into())),
        ("n", Value::Float64(1.0)),
    ]);
    world.write("owned:add", &other)?;
    world.follows(&[asked(LIST, RUN), asked(LIST, "q")], &nothing)?;
    world.network(false)?;
    let into = object([
        ("run", Value::String("q".into())),
        ("n", Value::Float64(1.0)),
        ("patch", object([("run", Value::String(RUN.into()))])),
    ]);
    world.write("owned:edit", &into)?;
    let shown = world.told(1, 0);
    let mut world = world.restarted(End::Closed, false, &nothing)?;
    world.follows(&[asked(LIST, RUN)], &nothing)?;
    let (pass, told) = exactly(&world.told(1, 0), "[n=1]");
    Ok((pass, format!("before {shown:?}, after {told}")))
}

fn answered(pack: &str, at: (&str, &Path)) -> Found {
    let queries = [asked(LIST, RUN)];
    let mut world = wrote(pack, at, &queries)?.restarted(End::Closed, true, &pushes)?;
    world.follows(&queries, &pushes)?;
    let unpushed = world.told(1, 0);
    let from = world.publications();
    world.network(false)?;
    let lost = world.told(1, from);
    world.network(true)?;
    world.socket.moved(&mut world.driven)?;
    world.quiet("ada", &nothing)?;
    let told = world.told(1, 0);
    let pass = unpushed.iter().all(|rows| rows == "[n=1]") && told == ["[n=1]"];
    Ok((
        pass,
        format!("push unanswered {unpushed:?}, then out of reach {lost:?}, in all {told:?}"),
    ))
}

fn unwatched(pack: &str, (program, dir): (&str, &Path)) -> Found {
    let mut world = World::reached(pack, program, dir)?;
    world.network(false)?;
    world.write("owned:add", &row(1.0))?;
    let mut world = world.restarted(End::Closed, false, &nothing)?;
    world.follows(&[asked(LIST, RUN)], &nothing)?;
    Ok(exactly(&world.told(1, 0), "[n=1]"))
}

fn edited(pack: &str, (program, dir): (&str, &Path)) -> Found {
    let queries = [asked(LIST, RUN)];
    let mut world = World::reached(pack, program, dir)?;
    world.write("owned:add", &row(1.0))?;
    world.write("owned:add", &row(2.0))?;
    world.follows(&queries, &nothing)?;
    world.network(false)?;
    world.write("owned:edit", &row(2.0))?;
    let rename = object([
        ("run", Value::String(RUN.into())),
        ("n", Value::Float64(1.0)),
        ("patch", object([("n", Value::Float64(3.0))])),
    ]);
    world.write("owned:edit", &rename)?;
    let mut world = world.restarted(End::Closed, false, &nothing)?;
    world.follows(&queries, &nothing)?;
    Ok(exactly(&world.told(1, 0), "[n=3]"))
}

fn settled(pack: &str, (program, dir): (&str, &Path)) -> Found {
    let queries = [asked(PAGE, RUN)];
    let mut world = World::reached(pack, program, dir)?;
    world.follows(&queries, &nothing)?;
    world.write("owned:add", &row(1.0))?;
    let mut world = world.restarted(End::Closed, false, &nothing)?;
    world.driven.touched = Some(Vec::new());
    world.follows(&queries, &nothing)?;
    let (pass, told) = exactly(&world.told(1, 0), "[n=1]");
    let [read, written] = world
        .driven
        .touched
        .iter()
        .flatten()
        .fold([0, 0], |[read, written], (_, [r, w])| {
            [read + r, written + w]
        });
    Ok((
        pass,
        format!("{told}, the watch read {read} and wrote {written} store entries"),
    ))
}

fn same(pack: &str, at: (&str, &Path)) -> Found {
    let queries = [asked(LIST, RUN)];
    let mut world = wrote(pack, at, &queries)?;
    world.driven.drive(vec![CoreInput::Unwatch { watch: 1 }])?;
    let from = world.publications();
    world.follows(&queries, &nothing)?;
    Ok(exactly(&world.told(1, from), "[n=1]"))
}

fn returned(pack: &str, at: (&str, &Path)) -> Found {
    let queries = [asked(LIST, RUN)];
    let mut world = wrote(pack, at, &queries)?.restarted(End::Closed, false, &nothing)?;
    world.follows(&queries, &nothing)?;
    world.network(true)?;
    world.socket.moved(&mut world.driven)?;
    world.quiet("ada", &nothing)?;
    let held = world.socket.rows("owned")?.len();
    let (pass, told) = exactly(&world.told(1, 0), "[n=1]");
    Ok((
        pass && held == 1,
        format!("{told}, deployment holds {held}"),
    ))
}

/// A count of the watched run, a row another client of `ada`'s added among the counted where
/// `elsewhere`: what it showed as the write was made, and after the restart.
fn counted(pack: &str, (program, dir): (&str, &Path), elsewhere: bool) -> Found {
    let queries = [asked(COUNT, RUN)];
    let mut world = World::reached(pack, program, dir)?;
    if elsewhere {
        let frame = serde_json::json!({
            "type": "Mutation",
            "requestId": 0,
            "udfPath": "owned:add",
            "args": [{ "run": RUN, "n": 5.0 }],
        });
        world
            .socket
            .read_as(Some(&super::paired::token("ada")), &frame.to_string())?;
    }
    world.follows(&queries, &nothing)?;
    world.network(false)?;
    world.write("owned:add", &row(1.0))?;
    let shown = world.told(1, 0);
    let mut world = world.restarted(End::Closed, false, &nothing)?;
    world.follows(&queries, &nothing)?;
    let told = world.told(1, 0);
    Ok((
        told.last() == shown.last() && told.len() == 1,
        format!("before {shown:?}, after {told:?}"),
    ))
}

fn counted_own(pack: &str, at: (&str, &Path)) -> Found {
    counted(pack, at, false)
}

fn counted_elsewhere(pack: &str, at: (&str, &Path)) -> Found {
    counted(pack, at, true)
}

type Case = fn(&str, (&str, &Path)) -> Found;

/// The one case over the notes demo's pack.
const MEMBER: &str = "a list keeps a co-member's row after a restart";

const CASES: &[(&str, Case)] = &[
    ("a list shows its unsent row after a restart", listed),
    ("a list shows its unsent row after a crash", crashed),
    (
        "a paginated list shows its unsent row after a restart",
        paged,
    ),
    (
        "a list shows its unsent row after an account switch",
        switched,
    ),
    (
        "a list shows a row patched into it after a restart",
        patched,
    ),
    (
        "a list keeps its unsent row when an answer lands first",
        answered,
    ),
    ("a list never watched shows its unsent row", unwatched),
    (
        "a list shows an unsent delete and edit after a restart",
        edited,
    ),
    ("a list with nothing unsent runs as before", settled),
    ("a list shows its unsent row in the same process", same),
    ("a list keeps its unsent row once reached", returned),
    (
        "a count of its own rows is the same after a restart",
        counted_own,
    ),
    (
        "a count over rows it lacks keeps the stored answer",
        counted_elsewhere,
    ),
];

pub(super) fn run(args: &[String]) -> ExitCode {
    let [notes, pack, program, dir] = args else {
        eprintln!(
            "usage: bench-core scale unsent <notes pack> <bench pack> <deployment socket> <dir>"
        );
        return ExitCode::FAILURE;
    };
    let dir = Path::new(dir);
    let mut held = true;
    let mut told = |gate: &str, found: Found| {
        let pass = found.as_ref().is_ok_and(|(pass, _)| *pass);
        held &= pass;
        let found = found.map_or_else(|error| error, |(_, found)| found);
        println!(
            "gate {}",
            serde_json::json!({ "gate": format!("unsent: {gate}"), "pass": pass, "found": found })
        );
    };
    for (at, (gate, case)) in CASES.iter().enumerate() {
        told(gate, case(pack, (program, &dir.join(at.to_string()))));
    }
    told(
        MEMBER,
        super::paired::streams::kept((notes, program, &dir.join("member"))),
    );
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
