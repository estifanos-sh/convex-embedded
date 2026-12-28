//! `outrun <bench pack> <deployment socket> <dir>`: the `outrun` gate
//! (docs/spec/fields/log.yaml, Outrun). A device writes a held field that moved from the value it
//! was born from, none of its chunks landed, beside a second device that watches the row. A value
//! its handler made stands; its argument written back leaves what was written while its push was
//! on the wire. One `gate` line a case.

use binding::{CallKind, CoreAnswer, CoreInput};
use std::path::Path;
use std::process::ExitCode;
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const WATCH: u32 = 1;

fn object<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Object(Object::from(entries))
}

/// The row's field as the deployment holds it, and as each device's watch last showed it.
type Held = (serde_json::Value, Vec<Option<Value>>);

struct World {
    socket: Socket,
    /// The writer's session, then the watcher's.
    devices: [Driven; 2],
}

impl World {
    fn open(pack: &str, program: &str, dir: &Path) -> Result<Self, String> {
        Ok(Self {
            socket: Socket::serving(program, "bench", 1)?,
            devices: [
                Driven::apart(pack, &dir.join("writer"))?,
                Driven::apart(pack, &dir.join("watcher"))?,
            ],
        })
    }

    fn settle(&mut self) -> Result<(), String> {
        // Twice, so the watcher hears what the writer's round committed.
        for _ in 0..2 {
            for (seat, device) in (0..).zip(&mut self.devices) {
                self.socket.seat(seat);
                self.socket.answer(device)?;
                self.socket.moved(device)?;
                self.socket.answer(device)?;
            }
        }
        Ok(())
    }

    fn watch(&mut self, name: &str, args: &Value) -> Result<(), String> {
        for device in &mut self.devices {
            device.published = Some(Vec::new());
            let call = device.next_call();
            device.drive(vec![CoreInput::Arrive { call, hosted: true }])?;
            let Some(CoreAnswer::Provider { provider }) = device.settled(call) else {
                return Err("no provider arrived".to_owned());
            };
            device.drive(vec![CoreInput::Watch {
                watch: WATCH,
                provider,
                request: request(CallKind::Query, name, args),
                hosted: true,
            }])?;
        }
        self.settle()
    }

    /// The writer's mutation. Its push is dropped with the connection while `meanwhile` commits,
    /// and sent again on the next.
    fn write(
        &mut self,
        name: &str,
        args: &Value,
        meanwhile: Option<(&str, serde_json::Value)>,
    ) -> Result<(), String> {
        let [writer, _] = &mut self.devices;
        let call = writer.next_call();
        writer.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, name, args),
        }])?;
        if let Some((name, args)) = meanwhile {
            self.socket.seat(0);
            self.socket
                .answering(writer, &|frame| frame["type"] == "Mutation")?;
            self.socket.write(name, &args)?;
            writer.drive(vec![CoreInput::Network { online: false }])?;
            writer.drive(vec![CoreInput::Network { online: true }])?;
        }
        self.settle()
    }

    fn held(&mut self, table: &str, field: &str) -> Result<Held, String> {
        let rows = self.socket.rows(table)?;
        let [row] = rows.as_slice() else {
            return Err(format!("{table} holds {} rows", rows.len()));
        };
        let shown = self.devices.iter().map(|device| {
            let last = device
                .published
                .iter()
                .flatten()
                .rfind(|publication| publication.subscribers.contains(&WATCH))?;
            let Some(CoreAnswer::Returned { value }) = &last.answer else {
                return None;
            };
            Value::decode(value).ok()?.get(field).cloned()
        });
        Ok((row[field].clone(), shown.collect()))
    }
}

/// The empty value the handler writes over a map another client filled since the row's insert.
fn made(pack: &str, program: &str, dir: &Path) -> Result<Held, String> {
    let mut world = World::open(pack, program, dir)?;
    let id = world.socket.write(
        "borns:insert",
        &serde_json::json!({"run": "made", "how": "alone", "field": "doc", "last": {}}),
    )?;
    world.socket.write(
        "borns:put",
        &serde_json::json!({"id": id, "field": "doc", "value": {"items": [{"n": 8}]}}),
    )?;
    let id = Value::String(id.as_str().ok_or("no row")?.into());
    world.watch("borns:row", &object([("id", id.clone())]))?;
    world.write(
        "borns:put",
        &object([
            ("id", id),
            ("field", Value::String("doc".into())),
            ("value", object([])),
        ]),
        None,
    )?;
    world.held("borns", "doc")
}

/// A text argument written back over a plain write that landed while its push was on the wire.
fn argued(pack: &str, program: &str, dir: &Path) -> Result<Held, String> {
    let mut world = World::open(pack, program, dir)?;
    let owned = world
        .socket
        .write("kinds:own", &serde_json::json!({"run": "argued"}))?;
    let id = owned["row"].as_str().ok_or("no row")?;
    let press = |mark: u8| serde_json::json!({"id": id, "kind": "text", "mark": mark, "note": owned["first"]});
    world.socket.write("raw:press", &press(0))?;
    world.watch(
        "kinds:get",
        &object([("run", Value::String("argued".into()))]),
    )?;
    world.write(
        "kinds:lay",
        &object([
            ("id", Value::String(id.into())),
            ("text", Value::String("az".into())),
        ]),
        Some(("raw:press", press(1))),
    )?;
    world.held("kinds", "text")
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, program, dir] = args else {
        eprintln!("usage: bench-core scale outrun <bench pack> <deployment socket> <dir>");
        return ExitCode::FAILURE;
    };
    let dir = Path::new(dir);
    let mut held = true;
    for (gate, found, deployed, shown) in [
        (
            "outrun: a value the handler made stands over a moved field",
            made(pack, program, &dir.join("made")),
            serde_json::json!({}),
            object([]),
        ),
        (
            "outrun: an argument written back leaves what a moved field holds",
            argued(pack, program, &dir.join("argued")),
            serde_json::json!("ba"),
            Value::String("ba".into()),
        ),
    ] {
        let pass = found == Ok((deployed, vec![Some(shown.clone()), Some(shown)]));
        held &= pass;
        println!(
            "gate {}",
            serde_json::json!({ "gate": gate, "pass": pass, "found": format!("{found:?}") })
        );
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
