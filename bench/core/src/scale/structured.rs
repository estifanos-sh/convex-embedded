//! `structured <pack> <socket> [seeds] [dir]`: the `structured` check's cases in process
//! (`packages/embedded/bench/structured.ts`), over the real kernel and driver and the bench
//! application's deployment (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). Each seed
//! draws the check's own history (its mulberry32 draws, step for step): 2 to 4 devices, each a
//! core of its own on one session of the deployment, edit one sheet (`structured:add`, `move`,
//! `type`, `retitle`, `remove`) and go offline (a relaunch with no deployment) and back. A device
//! online answers its socket until its call settles, as the check awaits each mutation, and each
//! other online device is handed the commit unasked; each seed runs twice, its pushes answered at
//! once (`eager`) or left on the wire until a later step answers them (`lazy`), as a live device's
//! write returns before its push lands, so a row inserted and typed into rides one push. Once
//! every device is back online and quiet, each one's hosted watch of `structured:snapshot` must
//! show what the deployment's own run of it answers (docs/spec/fields/merge.yaml, Head; Principles
//! 4 and 5).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The steps a case draws, the check's `STEPS`.
const STEPS: u32 = 24;
/// The writes a step draws from, the check's `WRITES`.
const WRITES: [&str; 7] = ["add", "add", "move", "type", "type", "retitle", "remove"];
/// The device's watches: the sheet held whole, and its snapshot.
const HELD: u32 = 1;
pub(super) const SNAPSHOT: u32 = 2;
/// The deployment's session that reads its own snapshot, apart from every device's.
const READER: u32 = 1_000;

/// mulberry32, as the check draws: `bench/structured.ts`'s `draw`.
struct Draw(u32);

impl Draw {
    fn below(&mut self, bound: u32) -> u32 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3D));
        let drawn = u64::from(t ^ (t >> 14)) * u64::from(bound);
        u32::try_from(drawn >> 32).unwrap_or(0)
    }
}

/// One drawn step: a device's write and its arguments, or its going offline or coming back.
enum Step {
    Online(bool),
    Write(&'static str, Vec<(&'static str, Value)>),
}

pub(super) fn object(run: &str, fields: &[(&'static str, Value)]) -> Value {
    let mut object = Object::new();
    object.insert("run", Value::String(run.to_owned()));
    for (name, value) in fields {
        object.insert(*name, value.clone());
    }
    Value::Object(object)
}

fn number(n: u32) -> Value {
    Value::Float64(f64::from(n))
}

/// A snapshot as the check prints it: the title, then each block's content in order.
fn shown(value: &Value) -> String {
    let Value::Object(sheet) = value else {
        return "null".to_owned();
    };
    let text = |value: Option<&Value>| match value {
        Some(Value::String(text)) => format!("{text:?}"),
        _ => "null".to_owned(),
    };
    let blocks = match sheet.get("blocks") {
        Some(Value::Array(blocks)) => blocks
            .iter()
            .map(|block| text(Some(block)))
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    format!(
        "title {} blocks [{}]",
        text(sheet.get("title")),
        blocks.join(",")
    )
}

/// The same snapshot from the deployment's JSON.
fn hosted(value: &serde_json::Value) -> String {
    if value.is_null() {
        return "null".to_owned();
    }
    let text = |value: &serde_json::Value| {
        value
            .as_str()
            .map_or_else(|| "null".to_owned(), |text| format!("{text:?}"))
    };
    let blocks = value["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(text)
        .collect::<Vec<_>>();
    format!(
        "title {} blocks [{}]",
        text(&value["title"]),
        blocks.join(",")
    )
}

/// One device: its core, and whether it replicates.
pub(super) struct Device {
    pub(super) driven: Driven,
    pub(super) online: bool,
}

pub(super) struct Case<'a> {
    pub(super) socket: Socket,
    pub(super) devices: Vec<Device>,
    pub(super) run: String,
    pub(super) log: &'a mut Vec<String>,
    /// Whether a device's call that settles on the device leaves its push unanswered until a
    /// later step answers its socket, as a live device's write returns before its push lands.
    pub(super) lazy: bool,
}

impl Case<'_> {
    /// Answers device `at`'s socket until it asks for nothing, then hands every other online
    /// device the commits since its last transition, until none asks for anything.
    pub(super) fn quiet(&mut self, at: usize) -> Result<(), String> {
        let Some(device) = self.devices.get_mut(at) else {
            return Ok(());
        };
        if !device.online {
            return Ok(());
        }
        self.socket.seat(u32::try_from(at).unwrap_or(u32::MAX));
        self.socket.answer(&mut device.driven)?;
        for (other, device) in self.devices.iter_mut().enumerate() {
            if other == at || !device.online {
                continue;
            }
            self.socket.seat(u32::try_from(other).unwrap_or(u32::MAX));
            self.socket.moved(&mut device.driven)?;
            self.socket.answer(&mut device.driven)?;
        }
        Ok(())
    }

    /// Opens device `at`'s watches, as the check's device watches the sheet while online.
    pub(super) fn watch(&mut self, at: usize) -> Result<(), String> {
        let run = self.run.clone();
        let Some(device) = self.devices.get_mut(at) else {
            return Ok(());
        };
        let args = object(&run, &[]);
        device.driven.drive(vec![
            CoreInput::Watch {
                watch: HELD,
                provider: 0,
                request: request(CallKind::Query, "structured:held", &args),
                hosted: true,
            },
            CoreInput::Watch {
                watch: SNAPSHOT,
                provider: 0,
                request: request(CallKind::Query, "structured:snapshot", &args),
                hosted: true,
            },
        ])?;
        self.quiet(at)
    }

    pub(super) fn relaunch(&mut self, at: usize, online: bool) -> Result<(), String> {
        let Some(device) = self.devices.get_mut(at) else {
            return Ok(());
        };
        device.driven.relaunch(online)?;
        device.online = online;
        if online {
            self.watch(at)?;
        }
        Ok(())
    }

    /// Runs `name` on device `at`, answering its socket until the call settles while online.
    pub(super) fn write(&mut self, at: usize, name: &str, args: &Value) -> Result<(), String> {
        let Some(device) = self.devices.get_mut(at) else {
            return Ok(());
        };
        let call = device.driven.next_call();
        device.driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, name, args),
        }])?;
        let mut answer = device.driven.settled(call);
        let online = device.online;
        if answer.is_none() {
            self.log.push(format!("device {at} {name}: forwarded"));
        }
        if online && (!self.lazy || answer.is_none()) {
            self.quiet(at)?;
            if answer.is_none() {
                answer = self
                    .devices
                    .get_mut(at)
                    .and_then(|device| device.driven.settled(call));
            }
        }
        match answer {
            Some(CoreAnswer::Returned { .. }) => Ok(()),
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                if !online && failure.message.contains("EMBEDDED_PENDING") {
                    self.log
                        .push(format!("device {at} {name}: pending offline"));
                    Ok(())
                } else {
                    Err(format!("device {at} {name} failed: {}", failure.message))
                }
            }
            Some(_) => Err(format!("device {at} {name} did not return")),
            None => Err(format!("device {at} {name} never settled")),
        }
    }

    /// The deployment's own run of the snapshot, over a session of its own.
    fn deployment(&mut self) -> Result<String, String> {
        self.socket.seat(READER);
        let frame = serde_json::json!({
            "type": "ModifyQuerySet",
            "baseVersion": 0,
            "newVersion": 1,
            "modifications": [{
                "type": "Add",
                "queryId": 0,
                "udfPath": "structured:snapshot",
                "args": [{ "run": self.run }],
            }],
        });
        let frames = self.socket.read(&frame.to_string())?;
        let transition: serde_json::Value = frames
            .first()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();
        Ok(hosted(&transition["modifications"][0]["value"]))
    }
}

/// One seed's case: its devices, and each disagreement with the deployment, or none.
fn case(
    pack: &str,
    program: &str,
    dir: &Path,
    seed: u32,
    lazy: bool,
    log: &mut Vec<String>,
) -> Result<(usize, Vec<String>), String> {
    let mut draw = Draw(seed);
    let count = 2 + draw.below(3) as usize;
    let run = format!("structured-{seed}");
    let mut socket = Socket::open(program)?;
    socket.write(
        "structured:create",
        &serde_json::json!({ "run": run, "name": "sheet" }),
    )?;
    let mut case = Case {
        socket,
        devices: Vec::new(),
        run,
        log,
        lazy,
    };
    let ran = (|| -> Result<Vec<String>, String> {
        for at in 0..count {
            let driven = Driven::apart(pack, &dir.join(format!("{seed}-{at}")))?;
            case.devices.push(Device {
                driven,
                online: true,
            });
            case.watch(at)?;
        }
        for _ in 0..STEPS {
            let at = draw.below(u32::try_from(count).unwrap_or(1)) as usize;
            let roll = draw.below(10);
            let step = if roll == 0 {
                Step::Online(!case.devices.get(at).is_some_and(|device| device.online))
            } else {
                let kind = WRITES.get(draw.below(7) as usize).copied().unwrap_or("add");
                let letter = ["a", "b", "c"]
                    .get(draw.below(3) as usize)
                    .copied()
                    .unwrap_or("a");
                let text = Value::String(letter.repeat(1 + draw.below(3) as usize));
                let args = match kind {
                    "add" => vec![("at", number(draw.below(6))), ("content", text)],
                    "move" => vec![
                        ("from", number(draw.below(6))),
                        ("to", number(draw.below(6))),
                    ],
                    "type" => vec![
                        ("index", number(draw.below(6))),
                        ("at", number(draw.below(4))),
                        ("text", text),
                    ],
                    "retitle" => vec![("at", number(draw.below(4))), ("text", text)],
                    _ => vec![("index", number(draw.below(6)))],
                };
                Step::Write(kind, args)
            };
            match step {
                Step::Online(online) => {
                    case.log.push(format!(
                        "device {at} {}",
                        if online { "online" } else { "offline" }
                    ));
                    case.relaunch(at, online)?;
                }
                Step::Write(kind, args) => {
                    let args = object(&case.run, &args);
                    case.log
                        .push(format!("device {at} {kind} {}", shown_args(&args)));
                    case.write(at, &format!("structured:{kind}"), &args)?;
                }
            }
        }
        for at in 0..count {
            if !case.devices.get(at).is_some_and(|device| device.online) {
                case.relaunch(at, true)?;
            }
        }
        for _ in 0..3 {
            for at in 0..count {
                case.quiet(at)?;
            }
        }
        let want = case.deployment()?;
        let mut failures = Vec::new();
        for (at, device) in case.devices.iter().enumerate() {
            let showing = device
                .driven
                .shown(SNAPSHOT)
                .and_then(|bytes| Value::decode(bytes).ok())
                .map_or_else(|| "loading".to_owned(), |value| shown(&value));
            if showing != want {
                failures.push(format!(
                    "device {at} shows {showing} where the deployment shows {want}"
                ));
            }
        }
        case.log.push(format!("deployment {want}"));
        Ok(failures)
    })();
    case.socket.close();
    ran.map(|failures| (count, failures))
}

fn shown_args(args: &Value) -> String {
    let Value::Object(fields) = args else {
        return String::new();
    };
    fields
        .iter()
        .filter(|(name, _)| *name != "run")
        .map(|(name, value)| match value {
            Value::String(text) => format!("{name} {text:?}"),
            Value::Float64(n) => format!("{name} {n}"),
            _ => name.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale structured <pack> <socket.mjs> [seeds] [dir]");
        return ExitCode::FAILURE;
    };
    let seeds: Vec<u32> = args.get(2).map_or_else(
        || (1..=10).collect(),
        |listed| listed.split(',').filter_map(|n| n.parse().ok()).collect(),
    );
    let dir = args.get(3).map_or_else(
        || std::env::temp_dir().join("device-harness/structured"),
        std::path::PathBuf::from,
    );
    let mut red = [0_u64; 2];
    for &seed in &seeds {
        for (lazy, schedule) in [(false, "eager"), (true, "lazy")] {
            let at = usize::from(lazy);
            let mut log = Vec::new();
            let line = match case(pack, program, &dir, seed, lazy, &mut log) {
                Ok((devices, failures)) if failures.is_empty() => serde_json::json!({
                    "seed": seed,
                    "schedule": schedule,
                    "devices": devices,
                    "pass": true,
                }),
                Ok((devices, failures)) => serde_json::json!({
                    "seed": seed,
                    "schedule": schedule,
                    "devices": devices,
                    "pass": false,
                    "failures": failures,
                    "steps": log,
                }),
                Err(error) => serde_json::json!({
                    "seed": seed,
                    "schedule": schedule,
                    "error": error,
                    "steps": log,
                }),
            };
            if line["pass"] != true
                && let Some(red) = red.get_mut(at)
            {
                *red += 1;
            }
            println!("{line}");
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    let [eager, lazy] = red;
    let pass = eager == 0 && lazy == 0;
    let cases = u64::try_from(seeds.len()).unwrap_or(u64::MAX);
    println!(
        "{}",
        bench_trace::gate(
            "core",
            "structured converges",
            "seeds whose device shows other than the deployment, pushes answered at once, then left on the wire",
            (cases, cases),
            (eager, lazy),
            "= 0",
            pass,
        )
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
