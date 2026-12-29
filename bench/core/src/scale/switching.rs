//! `switching <linear pack> <deployment socket> <dir>`: the `switching` gate
//! (docs/spec/sync/auth/switch.yaml, Paused). A device of the bench application asks actions and
//! mutations while its provider reads a token, and the `Authenticate`s and asked requests its
//! core sends are read in order. A token read is answered newest first, so the driver's, asked
//! after the kernel's admission of the same source, hears its provider before the kernel does.
//! One `gate` line.
//!
//! What a mutation's caller hears where the mutation is judged again before it ran
//! (docs/spec/runtime/kernel.yaml, Gated): it keeps its row across a process end, and a turn
//! takes it only where it stands (docs/spec/runtime/calls.yaml, Took). A hosted call the device
//! has not sent leaves with its account (docs/spec/patterns.yaml, Subject). One `gate` line each.

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Sourced, Stand};
use std::path::Path;
use std::process::ExitCode;
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const ACTION: &str = "actions:echo";
const MUTATION: &str = "raw:owns";

const TOLD: &str = "Authenticate User";
const TOLD_NOBODY: &str = "Authenticate None";
const ECHO: &str = "Action actions:echo";
const OWNS: &str = "Mutation raw:owns";

/// What a provider answers a token read with.
#[derive(Clone, Copy)]
enum Read {
    User,
    /// Another account's token.
    Other,
    Nobody,
    Failed,
}

struct Device {
    driven: Driven,
    socket: Socket,
    provider: u32,
}

impl Device {
    fn open(pack: &str, program: &str, dir: &Path) -> Result<Self, String> {
        let mut socket = Socket::serving(program, "bench", 1)?;
        socket.heard = Some(Vec::new());
        let mut driven = Driven::apart(pack, dir)?;
        driven.heard = Some(Vec::new());
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Observe {
            peers: false,
            keys: true,
            spans: false,
        }])?;
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Arrive { call, hosted: true }])?;
        let Some(CoreAnswer::Provider { provider }) = driven.settled(call) else {
            return Err("no provider arrived".to_owned());
        };
        Ok(Self {
            driven,
            socket,
            provider,
        })
    }

    fn auth(&mut self, source: Sourced) -> Result<(), String> {
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Auth {
            call,
            provider: self.provider,
            source,
            fresh: true,
        }])
    }

    /// Signs in and quiets, then asks for a new identity, its token not yet read.
    fn switch(&mut self) -> Result<(), String> {
        self.auth(Sourced::Opening)?;
        self.read(Read::User)?;
        self.sent();
        self.auth(Sourced::Again)
    }

    fn ask(&mut self, kind: CallKind, name: &str, stand: Stand) -> Result<(), String> {
        let text = Value::String("x".to_owned());
        let args = Value::Object(if name == MUTATION {
            Object::from([("run", text), ("n", Value::Float64(1.0))])
        } else {
            Object::from([("text", text)])
        });
        let call = self.driven.next_call();
        let request = binding::CallRequest {
            stand,
            ..request(kind, name, &args)
        };
        self.driven.drive(vec![CoreInput::Call { call, request }])
    }

    fn action(&mut self) -> Result<(), String> {
        self.ask(CallKind::Action, ACTION, Stand::Any)
    }

    fn mutation(&mut self) -> Result<(), String> {
        self.ask(CallKind::Mutation, MUTATION, Stand::Any)
    }

    /// Answers the deployment's socket and every token read until neither is asked more.
    fn read(&mut self, read: Read) -> Result<(), String> {
        let mut asked = Vec::new();
        loop {
            self.socket.answer(&mut self.driven)?;
            let heard = std::mem::take(self.driven.heard.get_or_insert_default());
            asked.extend(heard.into_iter().filter_map(|effect| match effect {
                CoreEffect::Auth { op, .. } => Some(op),
                _ => None,
            }));
            let Some(op) = asked.pop() else {
                return Ok(());
            };
            self.driven.drive(vec![CoreInput::Token {
                op,
                token: match read {
                    Read::User => Some(super::paired::token("ada")),
                    Read::Other => Some(super::paired::token("bob")),
                    Read::Nobody | Read::Failed => None,
                },
                failure: matches!(read, Read::Failed).then(|| binding::HostFailure {
                    kind: binding::HostFailureKind::Provider,
                    message: "the provider failed".to_owned(),
                }),
            }])?;
        }
    }

    /// Moves the device's clock to the wake its core asked for, and runs it.
    fn wake(&mut self) -> Result<(), String> {
        let at = self.driven.wake.ok_or("the core asks no wake")?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a wake is a whole millisecond past one this clock handed the core"
        )]
        let step = at.ceil() as u32;
        self.driven.step = self.driven.step.max(step);
        self.driven.drive(Vec::new())
    }

    /// The `Authenticate`s and asked requests the core sent since the last call of this.
    fn sent(&mut self) -> Vec<String> {
        std::mem::take(self.socket.heard.get_or_insert_default())
            .iter()
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .filter_map(|frame| match frame["type"].as_str()? {
                kind @ "Authenticate" => Some(format!("{kind} {}", frame["tokenType"].as_str()?)),
                kind @ ("Action" | "Mutation") => frame["udfPath"]
                    .as_str()
                    .filter(|path| [ACTION, MUTATION].contains(path))
                    .map(|path| format!("{kind} {path}")),
                _ => None,
            })
            .collect()
    }
}

type Steps = fn(&mut Device) -> Result<(), String>;

/// Each case's steps, and the frames it sends up to its last request.
const CASES: &[(&str, Steps, &[&str])] = &[
    (
        "action",
        |device| {
            device.switch()?;
            device.action()?;
            device.read(Read::User)
        },
        &[TOLD, ECHO],
    ),
    (
        "mutation",
        |device| {
            device.switch()?;
            device.mutation()?;
            device.read(Read::User)
        },
        &[TOLD, OWNS],
    ),
    (
        "provider",
        |device| {
            device.switch()?;
            let provider = device.provider;
            device.ask(CallKind::Action, ACTION, Stand::Provider { provider })?;
            device.read(Read::User)
        },
        &[TOLD, ECHO],
    ),
    (
        "first",
        |device| {
            device.auth(Sourced::Opening)?;
            device.action()?;
            device.read(Read::User)
        },
        &[TOLD, ECHO],
    ),
    (
        "nobody",
        |device| {
            device.switch()?;
            device.action()?;
            device.read(Read::Nobody)
        },
        &[TOLD_NOBODY, ECHO],
    ),
    (
        "order",
        |device| {
            device.switch()?;
            device.action()?;
            device.mutation()?;
            device.read(Read::User)
        },
        &[TOLD, ECHO, OWNS],
    ),
    // The kernel ends the session its provider failed, which answers an unsent action and keeps
    // an unsent mutation for the next session.
    (
        "failed",
        |device| {
            device.switch()?;
            device.action()?;
            device.mutation()?;
            device.read(Read::Failed)?;
            let early = device.sent();
            if !early.is_empty() {
                return Err(format!("sent under a failed read: {early:?}"));
            }
            device.wake()?;
            device.read(Read::User)
        },
        &[TOLD, OWNS],
    ),
];

/// What a caller heard, as a gate line spells it.
fn heard(answer: Option<&CoreAnswer>) -> String {
    match answer {
        None => "nothing".to_owned(),
        Some(CoreAnswer::Returned { .. }) => "value".to_owned(),
        Some(other) => format!("{other:?}"),
    }
}

/// A new provider of the device, which its next calls stand on.
fn arrived(device: &mut Device) -> Result<(), String> {
    let call = device.driven.next_call();
    device
        .driven
        .drive(vec![CoreInput::Arrive { call, hosted: true }])?;
    let Some(CoreAnswer::Provider { provider }) = device.driven.settled(call) else {
        return Err("no provider arrived".to_owned());
    };
    device.provider = provider;
    Ok(())
}

/// A device whose provider is signed in as `ada`.
fn signed(pack: &str, program: &str, dir: &Path) -> Result<Device, String> {
    let mut device = Device::open(pack, program, dir)?;
    device.auth(Sourced::Opening)?;
    device.read(Read::User)?;
    Ok(device)
}

/// Another provider signs in as `ada`.
fn returned(device: &mut Device) -> Result<(), String> {
    arrived(device)?;
    device.auth(Sourced::Opening)?;
    device.read(Read::User)
}

fn queued(device: &Device) -> Result<usize, String> {
    let mut queued = 0;
    device
        .driven
        .core
        .outbox_calls(&mut |_| queued += 1)
        .map_err(|error| error.to_string())?;
    Ok(queued)
}

/// The mutation `name` as the device's provider asks it.
fn asked(device: &mut Device, name: &str, args: Object) -> (u32, CoreInput<'static>) {
    let call = device.driven.next_call();
    let request = binding::CallRequest {
        stand: Stand::Provider {
            provider: device.provider,
        },
        ..request(CallKind::Mutation, name, &Value::Object(args))
    };
    (call, CoreInput::Call { call, request })
}

fn seed(device: &mut Device) -> (u32, CoreInput<'static>) {
    let args = Object::from([
        ("run", Value::String("p".into())),
        ("n", Value::Float64(1.0)),
    ]);
    asked(device, "spreads:seed", args)
}

/// A mutation that names rows only the deployment can map.
fn repay(device: &mut Device) -> (u32, CoreInput<'static>) {
    let pay = Object::from([
        ("owner", Value::String("alice".into())),
        ("salary", Value::Float64(1.0)),
    ]);
    let args = Object::from([
        (
            "secret",
            Value::String("j570e1r70w3ge1r70w3ge1r70w3gekrr".into()),
        ),
        (
            "vault",
            Value::String("j570j289144gj289144gj289144gjvs8".into()),
        ),
        ("run", Value::String("p".into())),
        ("pay", Value::Object(pay)),
    ]);
    asked(device, "vaults:repay", args)
}

/// What moves a fact a ready mutation is judged by, in the exchange that takes it.
#[derive(Clone, Copy)]
enum Moved {
    Stays,
    Retired,
    /// Another provider signs out, which moves where the store stands.
    Stand,
    /// Its provider's source is set again, which holds its gate until its token is read.
    Awaited,
}

fn ready(pack: &str, program: &str, dir: &Path, moved: Moved) -> Result<[String; 3], String> {
    let mut device = signed(pack, program, dir)?;
    let provider = device.provider;
    arrived(&mut device)?;
    let other = std::mem::replace(&mut device.provider, provider);
    let stood = device.driven.core.store_partition();
    let (call, input) = seed(&mut device);
    let mut inputs = vec![input];
    match moved {
        Moved::Stays => {}
        Moved::Retired => {
            inputs.push(CoreInput::Retire { provider: other });
            inputs.push(CoreInput::Retire { provider });
        }
        Moved::Stand => inputs.push(CoreInput::Auth {
            call: device.driven.next_call(),
            provider: other,
            source: Sourced::None,
            fresh: true,
        }),
        Moved::Awaited => inputs.push(CoreInput::Auth {
            call: device.driven.next_call(),
            provider,
            source: Sourced::Again,
            fresh: true,
        }),
    }
    device.driven.drive(inputs)?;
    let first = heard(device.driven.settled(call).as_ref());
    let stands = device.driven.core.store_partition() == stood;
    let held = format!(
        "outbox {}, the store stands as before {stands}",
        queued(&device)?
    );
    device.read(Read::User)?;
    returned(&mut device)?;
    let later = heard(device.driven.settled(call).as_ref());
    Ok([first, later, held])
}

/// A device-only mutation in the line behind one that waits, its provider retired.
fn behind(pack: &str, program: &str, dir: &Path, second: bool) -> Result<[String; 3], String> {
    let mut device = signed(pack, program, dir)?;
    let first = device.provider;
    if second {
        arrived(&mut device)?;
        device.provider = first;
    }
    let (waits, input) = repay(&mut device);
    device.driven.drive(vec![input])?;
    let args = Object::from([("run", Value::String("p".into()))]);
    let (local, input) = asked(&mut device, "local/spreads:seedLater", args);
    device.driven.drive(vec![input])?;
    let before = [waits, local].map(|call| heard(device.driven.settled(call).as_ref()));
    device
        .driven
        .drive(vec![CoreInput::Retire { provider: first }])?;
    let retired = heard(device.driven.settled(local).as_ref());
    returned(&mut device)?;
    let later = heard(device.driven.settled(local).as_ref());
    Ok([retired, later, format!("before {}", before.join(" "))])
}

/// The control: what each caller hears.
fn control(pack: &str, program: &str, dir: &Path) -> bool {
    let left = "Left";
    let cases = [
        (
            "ready",
            ready(pack, program, &dir.join("ready"), Moved::Stays),
            ["value", "nothing"],
        ),
        (
            "retired",
            ready(pack, program, &dir.join("retired"), Moved::Retired),
            ["nothing", "value"],
        ),
        (
            "stand",
            ready(pack, program, &dir.join("stand"), Moved::Stand),
            ["nothing", "value"],
        ),
        (
            "awaited",
            ready(pack, program, &dir.join("awaited"), Moved::Awaited),
            ["nothing", "value"],
        ),
        (
            "behind",
            behind(pack, program, &dir.join("behind"), false),
            [left, "nothing"],
        ),
        (
            "behind a second",
            behind(pack, program, &dir.join("second"), true),
            [left, "nothing"],
        ),
    ];
    let pass = cases.iter().all(|(_, found, [first, later])| {
        found
            .as_ref()
            .is_ok_and(|found| found[0] == *first && found[1] == *later)
    });
    let found: serde_json::Map<_, _> = cases
        .into_iter()
        .map(|(name, found, _)| (name.to_owned(), format!("{found:?}").into()))
        .collect();
    gate(
        "switching: a mutation judged again before it ran is answered as its account allows",
        pass,
        &found.into(),
    )
}

/// A ready mutation whose provider retires in the exchange that takes it, or with `retired` false
/// none does, and the process then ends: the rows of the outbox then, the commits of the mutation
/// once the account is named again, and the refused revisions kept.
fn survives(
    pack: &str,
    program: &str,
    dir: &Path,
    retired: bool,
) -> Result<(usize, usize, usize), String> {
    let mut device = signed(pack, program, dir)?;
    let (_, input) = seed(&mut device);
    let mut inputs = vec![input];
    if retired {
        inputs.push(CoreInput::Retire {
            provider: device.provider,
        });
    }
    device.driven.drive(inputs)?;
    let held = queued(&device)?;
    let Device {
        driven,
        socket,
        provider,
    } = device;
    let mut device = Device {
        driven: driven.relaunch_crashed(false)?,
        socket,
        provider,
    };
    returned(&mut device)?;
    let mut inserted = 0;
    device
        .driven
        .core
        .outbox_calls(&mut |queued| inserted += queued.inserts.len())
        .map_err(|error| error.to_string())?;
    // `spreads:seed` inserts a row and its child.
    let commits = inserted / 2;
    let refused = device
        .driven
        .core
        .refused_all()
        .map_err(|error| error.to_string())?;
    Ok((held, commits, refused.len()))
}

fn kept(pack: &str, program: &str, dir: &Path) -> bool {
    let retired = survives(pack, program, &dir.join("kept"), true);
    let stays = survives(pack, program, &dir.join("stayed"), false);
    let pass = retired == Ok((1, 1, 0)) && stays == Ok((1, 1, 0));
    gate(
        "switching: a mutation that waits has its row, which a process end keeps",
        pass,
        &format!("(outbox, commits, refused): retired {retired:?}, stays {stays:?}").into(),
    )
}

type Ask = fn(&mut Device) -> Result<u32, String>;

/// A hosted mutation.
fn hosted(device: &mut Device) -> Result<u32, String> {
    let args = Object::from([
        ("run", Value::String("x".into())),
        ("n", Value::Float64(1.0)),
    ]);
    let (call, input) = asked(device, MUTATION, args);
    device.driven.drive(vec![input])?;
    Ok(call)
}

/// A hosted mutation behind a write of the device's that the deployment has not seen.
fn behind_write(device: &mut Device) -> Result<u32, String> {
    let (seeded, input) = seed(device);
    device.driven.drive(vec![input])?;
    if device.driven.settled(seeded).is_none() {
        return Err("the device wrote no row".to_owned());
    }
    hosted(device)
}

/// An action given the id of a row the device wrote, which waits for the hosted id it maps to.
fn mapping(device: &mut Device) -> Result<u32, String> {
    let (seeded, input) = seed(device);
    device.driven.drive(vec![input])?;
    let Some(CoreAnswer::Returned { value }) = device.driven.settled(seeded) else {
        return Err("the device wrote no row".to_owned());
    };
    let id = Value::decode(&value).map_err(|error| error.to_string())?;
    let call = device.driven.next_call();
    let request = binding::CallRequest {
        stand: Stand::Provider {
            provider: device.provider,
        },
        ..request(
            CallKind::Action,
            ACTION,
            &Value::Object(Object::from([("text", id)])),
        )
    };
    device
        .driven
        .drive(vec![CoreInput::Call { call, request }])?;
    Ok(call)
}

/// A hosted call `ada` asks out of reach, the device then in reach again, signed in as `bob`
/// where `switches`, and as `ada` once more after: whether the store moved, how often the request
/// `frame` was sent as each, and what the caller heard by then.
fn follows(
    pack: &str,
    program: &str,
    dir: &Path,
    (ask, frame): (Ask, &str),
    switches: bool,
) -> Result<(bool, [usize; 2], [String; 2]), String> {
    let mut device = signed(pack, program, dir)?;
    let stood = device.driven.core.store_partition();
    device
        .driven
        .drive(vec![CoreInput::Network { online: false }])?;
    device.read(Read::User)?;
    let call = ask(&mut device)?;
    device.read(Read::User)?;
    if let Some(answer) = device.driven.settled(call) {
        return Err(format!("answered out of reach: {answer:?}"));
    }
    let sends = |device: &mut Device| device.sent().iter().filter(|sent| *sent == frame).count();
    if sends(&mut device) > 0 {
        return Err("sent out of reach".to_owned());
    }
    let read = if switches { Read::Other } else { Read::User };
    if switches {
        device.auth(Sourced::Again)?;
        device.read(read)?;
    }
    device
        .driven
        .drive(vec![CoreInput::Network { online: true }])?;
    device.read(read)?;
    let moved = device.driven.core.store_partition() != stood;
    let first = sends(&mut device);
    let told = heard(device.driven.settled(call).as_ref());
    device.auth(Sourced::Again)?;
    device.read(Read::User)?;
    Ok((
        moved,
        [first, sends(&mut device)],
        [told, heard(device.driven.settled(call).as_ref())],
    ))
}

fn followed(pack: &str, program: &str, dir: &Path) -> bool {
    let cases: [(&str, &str, (Ask, &str)); 2] = [
        (
            "switching: a hosted mutation behind an unpushed write leaves with its account",
            "mutation",
            (behind_write, OWNS),
        ),
        (
            "switching: an action waiting on an id mapping leaves with its account",
            "action",
            (mapping, ECHO),
        ),
    ];
    let pass = cases.into_iter().fold(true, |pass, (name, at, ask)| {
        let dir = dir.join(at);
        let switched = follows(pack, program, &dir.join("switched"), ask, true);
        let stayed = follows(pack, program, &dir.join("stayed"), ask, false);
        let told = |first: &str| [first.to_owned(), "nothing".to_owned()];
        gate(
            name,
            switched == Ok((true, [0, 0], told("Left")))
                && stayed == Ok((false, [1, 0], told("value"))),
            &format!(
                "(the store moved, sends as the next account and as the first again, heard): \
                 switched {switched:?}, stayed {stayed:?}"
            )
            .into(),
        ) && pass
    });
    taken_once(pack, program, &dir.join("taken")) && pass
}

/// A hosted mutation with no write ahead of it goes to the driver, which sends it as the next
/// account: one a socket took is not answered `Left`.
fn taken_once(pack: &str, program: &str, dir: &Path) -> bool {
    let found = follows(pack, program, dir, (hosted, OWNS), true);
    gate(
        "switching: a hosted mutation a socket took is not answered Left",
        found
            .as_ref()
            .is_ok_and(|(_, sends, heard)| *sends == [0, 0] || heard[0] != "Left"),
        &format!("(the store moved, sends, heard): {found:?}").into(),
    )
}

/// A mutation that arrives with its account already unnamed: what a turn takes as its provider
/// retires, once the account is named again, and after.
fn takes(pack: &str, program: &str, dir: &Path) -> Result<[u32; 3], String> {
    let mut device = signed(pack, program, dir)?;
    device.driven.core.took();
    let (call, input) = repay(&mut device);
    device.driven.drive(vec![
        input,
        CoreInput::Retire {
            provider: device.provider,
        },
    ])?;
    if let Some(answer) = device.driven.settled(call) {
        return Err(format!("answered {answer:?} as its provider retired"));
    }
    let unnamed = device.driven.core.took();
    returned(&mut device)?;
    let named = device.driven.core.took();
    device.read(Read::User)?;
    Ok([unnamed, named, device.driven.core.took()])
}

fn taken(pack: &str, program: &str, dir: &Path) -> bool {
    let found = takes(pack, program, &dir.join("taken"));
    gate(
        "switching: a turn takes a mutation where it stands, once",
        found == Ok([0, 1, 0]),
        &format!("took as it arrived unnamed, once named, and after: {found:?}").into(),
    )
}

fn gate(gate: &str, pass: bool, found: &serde_json::Value) -> bool {
    println!(
        "gate {}",
        serde_json::json!({ "gate": gate, "pass": pass, "found": found })
    );
    pass
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, program, dir] = args else {
        eprintln!("usage: bench-core scale switching <linear pack> <deployment socket> <dir>");
        return ExitCode::FAILURE;
    };
    let mut pass = true;
    let mut cases = serde_json::Map::new();
    for (name, steps, expected) in CASES {
        let outcome =
            Device::open(pack, program, &Path::new(dir).join(name)).and_then(|mut device| {
                steps(&mut device)?;
                Ok(device.sent())
            });
        pass &= outcome.as_ref().is_ok_and(|sent| {
            let asked = sent
                .iter()
                .rposition(|frame| !frame.starts_with("Authenticate"));
            asked.is_some_and(|last| sent[..=last] == **expected)
        });
        cases.insert((*name).to_owned(), format!("{outcome:?}").into());
    }
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "switching: a request asked while a token is owed goes after the new Authenticate",
            "pass": pass,
            "cases": cases,
        })
    );
    let dir = Path::new(dir);
    let pass = control(pack, program, dir) && pass;
    let pass = kept(pack, program, dir) && pass;
    let pass = followed(pack, program, dir) && pass;
    let pass = taken(pack, program, dir) && pass;
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
