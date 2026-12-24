//! `sown <pack> <socket> [dir]`: edits a device writes on the seed of a row's value, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob adds a mark of his own to a
//! value offline, handing its mutation the value whole as an argument the validator declares, while
//! someone else adds theirs, and comes back: the value holds every mark once, whatever its kind
//! (docs/spec/principles.yaml, `NoLoss`; docs/spec/fields/log.yaml, Sown, Rekeyed). So it does of
//! his second edit, of his and Carol's sent on one seed, and of one sent as someone goes on typing,
//! by replicated writes or plain ones, where the deployment refuses his push `embeddedRekey` at
//! most once.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use serde_json::json;
use value::Value;

use super::{Driven, Peer, ROUNDS, World, object};
use crate::scale::scratch;

const RUN: &str = "sown";
/// The rounds someone else types in as Bob's edit goes.
const TYPED: u32 = 8;
/// The marks an object or a list of ids takes.
const LETTERS: usize = 5;
const KINDS: [&str; 8] = [
    "text", "rich", "count", "set", "order", "map", "list", "tree",
];

/// How a case writes besides Bob's edit offline.
#[derive(Clone, Copy, PartialEq)]
enum When {
    /// One replicated write lands before he returns.
    Once,
    /// The same, after an edit of his own on the chunks' first answer landed.
    Second,
    /// Carol sends hers on the same seed, of a field a write started.
    Both,
    /// Carol sends hers on the same seed, of a field no write started.
    Unstarted,
    /// A replicated write lands in each of [`TYPED`] rounds as his edit goes.
    Typed,
    /// The same of plain writes, of a field no replicated write started.
    Plain,
}

const WHENS: [(When, &str); 6] = [
    (When::Once, "edited once"),
    (When::Second, "edited after an edit that landed"),
    (When::Both, "edited by two devices on one seed"),
    (
        When::Unstarted,
        "edited by two devices on the seed nothing started",
    ),
    (When::Typed, "edited as someone types"),
    (When::Plain, "edited as plain writes move it"),
];

fn letter(mark: u32) -> char {
    char::from_u32(97 + mark).unwrap_or('?')
}

/// `row`'s column of `kind` with `mark` added, as a client builds the argument of `kinds:lay`.
fn laid(row: &Value, kind: &str, mark: u32, notes: &[Value]) -> Option<(&'static str, Value)> {
    let number = Value::Float64(mark.into());
    let front = |held: Option<&Value>, item: Value| {
        let mut items = vec![item];
        if let Some(Value::Array(held)) = held {
            items.extend(held.iter().cloned());
        }
        Value::Array(items)
    };
    let within = |field: &str, name: &str, value: Value| {
        let Value::Object(mut held) = row.get(field)?.clone() else {
            return None;
        };
        held.insert(name, value);
        Some(Value::Object(held))
    };
    let typed = |text: &Value| Some(Value::String(format!("{}{}", letter(mark), text.as_str()?)));
    Some(match kind {
        "text" => ("text", typed(row.get("text")?)?),
        "rich" => (
            "rich",
            within("rich", "text", typed(row.get("rich")?.get("text")?)?)?,
        ),
        "count" => {
            let Value::Float64(held) = row.get("count")? else {
                return None;
            };
            (
                "count",
                Value::Float64(held + 10_f64.powi(mark.cast_signed())),
            )
        }
        "set" => ("set", front(row.get("set"), number)),
        "order" => (
            "order",
            front(row.get("order"), notes.get(mark as usize)?.clone()),
        ),
        "map" => ("map", within("map", &letter(mark).to_string(), number)?),
        "list" => {
            let item = object(&[("n", number), ("v", Value::Float64(0.0))]);
            let items = front(row.get("nested")?.get("list"), item);
            ("nested", within("nested", "list", items)?)
        }
        _ => {
            let items = front(row.get("nested")?.get("tree"), object(&[("v", number)]));
            ("nested", within("nested", "tree", items)?)
        }
    })
}

/// The marks `row`'s column of `kind` holds, in order, each as often as it holds it.
fn marks(row: &Value, kind: &str, notes: &[Value]) -> Option<Vec<u32>> {
    let numbers = |held: Option<&Value>, name: Option<&str>| {
        let Some(Value::Array(held)) = held else {
            return Some(Vec::new());
        };
        held.iter()
            .map(
                |item| match name.map_or(Some(item), |name| item.get(name))? {
                    Value::Float64(mark) => format!("{mark:.0}").parse().ok(),
                    _ => None,
                },
            )
            .collect::<Option<Vec<u32>>>()
    };
    let letters = |text: &Value| {
        let text = text.as_str()?;
        Some(
            text.chars()
                .map(|held| u32::from(held).wrapping_sub(97))
                .collect(),
        )
    };
    let mut marks: Vec<u32> = match kind {
        "text" => letters(row.get("text")?)?,
        "rich" => letters(row.get("rich")?.get("text")?)?,
        "count" => {
            let Value::Float64(held) = row.get("count")? else {
                return None;
            };
            let mut left: u64 = format!("{held:.0}").parse().ok()?;
            let mut marks = Vec::new();
            for mark in 0.. {
                if left == 0 {
                    break;
                }
                marks.extend((0..left % 10).map(|_| mark));
                left /= 10;
            }
            marks
        }
        "set" => numbers(row.get("set"), None)?,
        "order" => {
            let Value::Array(held) = row.get("order")? else {
                return None;
            };
            let place = |id: &Value| notes.iter().position(|note| note == id);
            (held.iter())
                .map(|id| u32::try_from(place(id)?).ok())
                .collect::<Option<Vec<u32>>>()?
        }
        "map" => (0..26)
            .filter(|mark| {
                row.get("map")
                    .is_some_and(|map| map.get(&letter(*mark).to_string()).is_some())
            })
            .collect(),
        "list" => numbers(row.get("nested")?.get("list"), Some("n"))?,
        _ => numbers(row.get("nested")?.get("tree"), Some("v"))?,
    };
    marks.sort_unstable();
    Some(marks)
}

struct Sown {
    world: World,
    kind: &'static str,
    id: Value,
    notes: Vec<Value>,
    /// The marks written so far.
    made: u32,
}

impl Sown {
    fn shown(&mut self, at: usize) -> Result<Value, String> {
        let run = object(&[("run", Value::String(RUN.to_owned()))]);
        let row = self.world.loaded(at, CallKind::Query, "kinds:get", &run)?;
        row.ok_or_else(|| format!("device {at}'s row never loads"))
    }

    /// The next mark, written on the deployment by `name`.
    fn press(&mut self, name: &str) -> Result<(), String> {
        let mark = self.mark();
        let note = self.notes.get(mark as usize).or_else(|| self.notes.first());
        let (id, note) = (self.id.as_str().zip(note.and_then(Value::as_str))).ok_or("no id")?;
        let args = json!({ "id": id, "kind": self.kind, "mark": mark, "note": note });
        self.world.socket.write(name, &args).map(drop)
    }

    fn mark(&mut self) -> u32 {
        self.made += 1;
        self.made - 1
    }

    /// Device `at` adds the next mark to the value it shows.
    fn edit(&mut self, at: usize) -> Result<(), String> {
        let row = self.shown(at)?;
        let mark = self.mark();
        let (field, value) = laid(&row, self.kind, mark, &self.notes)
            .ok_or_else(|| format!("device {at} shows no {}", self.kind))?;
        let args = object(&[
            ("id", row.get("_id").cloned().ok_or("no id")?),
            (field, value),
        ]);
        self.world
            .loaded(at, CallKind::Mutation, "kinds:lay", &args)
            .map(drop)
    }
}

/// The marks written, those each device shows, and the pushes refused `embeddedRekey`.
fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
    (kind, when): (&'static str, When),
) -> Result<(u32, Vec<Vec<u32>>, usize), String> {
    let mut world = World::open(program)?;
    let mut notes = Vec::new();
    let mut id = Value::Null;
    for made in 0..3 {
        let ids = world.socket.write("kinds:own", &json!({ "run": RUN }))?;
        let named = |name: &str| ids[name].as_str().map(|id| Value::String(id.to_owned()));
        notes.extend(named("first").into_iter().chain(named("second")));
        if made == 0 {
            id = named("row").ok_or("kinds:own returned no row")?;
        }
    }
    let mut sown = Sown {
        world,
        kind,
        id,
        notes,
        made: 0,
    };
    let started = !matches!(when, When::Unstarted | When::Plain);
    let other = if started { "kinds:press" } else { "raw:press" };
    sown.press(other)?;
    sown.press(other)?;
    let pair = matches!(when, When::Both | When::Unstarted);
    for (user, session) in [("bob", 1), ("carol", 2)]
        .into_iter()
        .take(1 + usize::from(pair))
    {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
        peer.boot()?;
        sown.world.peers.push(peer);
    }
    sown.world.settle()?;
    let run = object(&[("run", Value::String(RUN.to_owned()))]);
    let devices = sown.world.peers.len();
    for at in 0..devices {
        sown.world
            .loaded(at, CallKind::Query, "kinds:notes", &run)?;
        sown.shown(at)?;
    }
    if when == When::Second {
        sown.edit(0)?;
        sown.world.settle()?;
    }
    for at in 0..devices {
        sown.world.network(at, false)?;
    }
    for at in 0..devices {
        sown.edit(at)?;
    }
    if when != When::Unstarted {
        sown.press(other)?;
    }
    sown.world.socket.heard = Some(Vec::new());
    for at in 0..devices {
        sown.world.network(at, true)?;
    }
    if matches!(when, When::Typed | When::Plain) {
        for _ in 0..TYPED {
            sown.world.round(&mut vec![false; devices])?;
            if sown.made as usize >= LETTERS && matches!(kind, "order" | "map") {
                break;
            }
            sown.press(other)?;
        }
    }
    sown.world.settle_within(ROUNDS)?;
    let heard = sown.world.socket.heard.take().unwrap_or_default();
    let refused = (heard.iter())
        .filter(|frame| frame.contains("MutationResponse") && frame.contains("embeddedRekey"))
        .count();
    let mut held = Vec::new();
    for at in 0..devices {
        let row = sown.shown(at)?;
        held.push(marks(&row, kind, &sown.notes).ok_or_else(|| format!("{row:?}"))?);
    }
    sown.world.socket.close();
    Ok((sown.made, held, refused))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale sown <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "sown");
    let mut passes = true;
    for (when, name) in WHENS {
        let (mut wrong, mut most) = (Vec::new(), 0);
        for kind in KINDS {
            let at = dir.join(format!("{kind}-{name}").replace(' ', "-"));
            let measured = std::fs::create_dir_all(&at)
                .map_err(|error| format!("{}: {error}", at.display()))
                .and_then(|()| measured(pack, program, &at, (kind, when)));
            let (made, shown, refused) = match measured {
                Ok(measured) => measured,
                Err(error) => {
                    eprintln!("sown: {kind} {name}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            println!(
                "sown {}",
                json!({ "kind": kind, "when": name, "made": made, "shown": shown, "refused": refused })
            );
            if shown.iter().any(|shown| !shown.iter().copied().eq(0..made)) {
                wrong.push(kind);
            }
            most = most.max(refused);
        }
        passes &= bench_trace::exact(
            "",
            &format!("kinds of value {name} that lose a mark or double one"),
            "kinds",
            wrong.len() as u64,
            0,
        );
        passes &= bench_trace::within(
            "",
            &format!("pushes of one value {name} refused to be keyed again, one a device"),
            "pushes",
            1,
            1 + u64::from(matches!(when, When::Both | When::Unstarted)),
            most as u64,
            most as u64,
        );
    }
    if passes {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
