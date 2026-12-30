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
    /// A token with a minute to live.
    Lapsed,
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
        self.reading(read, &|_| false).map(drop)
    }

    /// Answers as [`Self::read`] does, but keeps back the answer to the first query set change
    /// after each token and every frame behind it, so an identity read goes unanswered: the
    /// frames kept.
    fn holding(&mut self, read: Read) -> Result<Vec<CoreInput<'static>>, String> {
        self.reading(read, &|asked| asked == "query")
    }

    fn reading(
        &mut self,
        read: Read,
        late: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<CoreInput<'static>>, String> {
        let mut asked = Vec::new();
        let mut kept = Vec::new();
        loop {
            kept.extend(self.socket.answering_late(&mut self.driven, late)?);
            let heard = std::mem::take(self.driven.heard.get_or_insert_default());
            asked.extend(heard.into_iter().filter_map(|effect| match effect {
                CoreEffect::Auth { op, .. } => Some(op),
                _ => None,
            }));
            let Some(op) = asked.pop() else {
                return Ok(kept);
            };
            self.driven.drive(vec![CoreInput::Token {
                op,
                token: match read {
                    Read::User => Some(super::paired::token("ada")),
                    Read::Other => Some(super::paired::token("bob")),
                    Read::Lapsed => Some(super::paired::lapsing("ada")),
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
    // The kernel ends the session its provider failed, and keeps the action and the mutation it
    // never handed for the next session.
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
        &[TOLD, ECHO, OWNS],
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

/// An action.
fn acted(device: &mut Device) -> Result<u32, String> {
    let call = device.driven.next_call();
    let args = Value::Object(Object::from([("text", Value::String("x".into()))]));
    let request = request(CallKind::Action, ACTION, &args);
    device
        .driven
        .drive(vec![CoreInput::Call { call, request }])?;
    Ok(call)
}

/// A replicated mutation the device's run refuses, which the deployment decides.
fn forwarded(device: &mut Device) -> Result<u32, String> {
    let args = Object::from([("run", Value::String("nowhere".into()))]);
    let (call, input) = asked(device, "spreads:place", args);
    device.driven.drive(vec![input])?;
    Ok(call)
}

/// What a caller heard, a failure by its code.
fn told(answer: Option<&CoreAnswer>) -> String {
    match answer {
        Some(CoreAnswer::Failed { failure }) => failure
            .code
            .clone()
            .unwrap_or_else(|| failure.message.clone()),
        Some(CoreAnswer::Threw { .. }) => "threw".to_owned(),
        Some(CoreAnswer::Returned { value }) => Value::decode(value)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .filter(|value| value.contains("session-") || value == "nobody")
            .unwrap_or_else(|| "value".to_owned()),
        other => heard(other),
    }
}

/// The mutation and action requests naming `frame` the core sent since the last count.
fn sends(device: &mut Device, frame: &str) -> usize {
    std::mem::take(device.socket.heard.get_or_insert_default())
        .iter()
        .filter(|text| {
            serde_json::from_str::<serde_json::Value>(text).is_ok_and(|sent| {
                matches!(sent["type"].as_str(), Some("Mutation" | "Action")) && text.contains(frame)
            })
        })
        .count()
}

/// The last status the core reported since the last read: its mutations and actions in flight,
/// and whether it names the oldest.
fn inflight(device: &Device) -> Option<(u32, u32, bool)> {
    device
        .driven
        .heard
        .iter()
        .flatten()
        .rev()
        .find_map(|effect| match effect {
            CoreEffect::Status { status } => Some((
                status.inflight_mutations,
                status.inflight_actions,
                status.time_of_oldest_inflight_request.is_some(),
            )),
            _ => None,
        })
}

/// Where a call is as its account changes.
#[derive(Clone, Copy)]
enum Where {
    /// Asked with the network off.
    Out,
    /// Asked in reach, on the socket and unanswered when the socket drops.
    Socket,
}

#[derive(Debug, PartialEq)]
struct Followed {
    moved: bool,
    /// The requests sent once in reach again, then as the first account again.
    sent: [usize; 2],
    heard: [String; 2],
}

/// A hosted call `ada` asks, the network then off and in reach again, signed in as `bob` where
/// `switches`, and as `ada` once more after.
fn follows(
    pack: &str,
    program: &str,
    dir: &Path,
    (ask, frame): (Ask, &str),
    (at, switches): (Where, bool),
) -> Result<Followed, String> {
    let mut device = signed(pack, program, dir)?;
    let stood = device.driven.core.store_partition();
    let offline = || vec![CoreInput::Network { online: false }];
    if let Where::Out = at {
        device.driven.drive(offline())?;
        device.read(Read::User)?;
    }
    sends(&mut device, frame);
    let call = ask(&mut device)?;
    if let Where::Socket = at {
        device
            .socket
            .answering(&mut device.driven, &|sent| sent.to_string().contains(frame))?;
        let taken = sends(&mut device, frame);
        if taken != 1 {
            return Err(format!("the socket took {taken} requests"));
        }
        device.driven.drive(offline())?;
    }
    device.read(Read::User)?;
    if let Some(answer) = device.driven.settled(call) {
        return Err(format!("answered out of reach: {answer:?}"));
    }
    if sends(&mut device, frame) > 0 {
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
    let first = sends(&mut device, frame);
    let heard = told(device.driven.settled(call).as_ref());
    device.auth(Sourced::Again)?;
    device.read(Read::User)?;
    Ok(Followed {
        moved,
        sent: [first, sends(&mut device, frame)],
        heard: [heard, told(device.driven.settled(call).as_ref())],
    })
}

/// The name, the call, where it is, what its caller hears at a switch and without one, and how
/// often it is sent as the first account again: a forward's stored row sends it once more.
type Case<'a> = (
    &'a str,
    &'a str,
    (Ask, &'a str),
    Where,
    &'a str,
    &'a str,
    usize,
);

fn followed(pack: &str, program: &str, dir: &Path) -> bool {
    const INDETERMINATE: &str = "EMBEDDED_HOSTED_INDETERMINATE";
    let out = Where::Out;
    let socket = Where::Socket;
    let cases: [Case<'_>; 6] = [
        (
            "switching: a hosted mutation behind an unpushed write leaves with its account",
            "behind",
            (behind_write, MUTATION),
            out,
            "Left",
            "value",
            0,
        ),
        (
            "switching: an action waiting on an id mapping leaves with its account",
            "mapping",
            (mapping, ACTION),
            out,
            "Left",
            "value",
            0,
        ),
        (
            "switching: a hosted mutation asked out of reach leaves with its account",
            "mutation",
            (hosted, MUTATION),
            out,
            "Left",
            "value",
            0,
        ),
        (
            "switching: an action asked out of reach goes once, or leaves with its account",
            "action",
            (acted, ACTION),
            out,
            "Left",
            "value",
            0,
        ),
        (
            "switching: a hosted mutation a socket took is indeterminate once its account left",
            "taken",
            (hosted, MUTATION),
            socket,
            INDETERMINATE,
            "value",
            0,
        ),
        (
            "switching: a forward a socket took is left, and kept, once its account left",
            "forward",
            (forwarded, "spreads:place"),
            socket,
            "Left",
            "threw",
            1,
        ),
    ];
    cases
        .into_iter()
        .fold(true, |pass, (name, at, ask, place, left, kept, again)| {
            let dir = dir.join(at);
            let switched = follows(pack, program, &dir.join("switched"), ask, (place, true));
            let stayed = follows(pack, program, &dir.join("stayed"), ask, (place, false));
            let expect = |moved: bool, sent: [usize; 2], heard: &str| Followed {
                moved,
                sent,
                heard: [heard.to_owned(), "nothing".to_owned()],
            };
            let right = switched == Ok(expect(true, [0, again], left))
                && stayed == Ok(expect(false, [1, 0], kept));
            gate(
                name,
                right,
                &format!("switched {switched:?}, stayed {stayed:?}").into(),
            ) && pass
        })
}

/// A hosted mutation of no provider.
fn anyone(device: &mut Device, name: &str) -> Result<u32, String> {
    let args = if name == MUTATION {
        Object::from([
            ("run", Value::String("x".into())),
            ("n", Value::Float64(1.0)),
        ])
    } else {
        Object::default()
    };
    let call = device.driven.next_call();
    let request = request(CallKind::Mutation, name, &Value::Object(args));
    device
        .driven
        .drive(vec![CoreInput::Call { call, request }])?;
    Ok(call)
}

const SEEN: u32 = 1;

/// The answers published to the hosted watch since the last call of this.
fn shows(device: &mut Device) -> Vec<String> {
    std::mem::take(device.driven.published.get_or_insert_default())
        .iter()
        .filter(|publication| publication.subscribers.contains(&SEEN))
        .map(|publication| told(publication.answer.as_ref()))
        .collect()
}

fn watched(device: &mut Device) -> Result<(), String> {
    let provider = device.provider;
    device.driven.drive(vec![CoreInput::Watch {
        watch: SEEN,
        provider,
        request: request(
            CallKind::Query,
            "raw:seen",
            &Value::Object(Object::default()),
        ),
        hosted: true,
    }])
}

/// A mutation waiting as the socket reconnects with a token that lapsed: whom it ran as.
fn lapsed(pack: &str, program: &str, dir: &Path) -> Result<(usize, String), String> {
    let mut device = Device::open(pack, program, dir)?;
    device.auth(Sourced::Opening)?;
    device.read(Read::Lapsed)?;
    device
        .driven
        .drive(vec![CoreInput::Network { online: false }])?;
    device.read(Read::User)?;
    let (call, input) = asked(&mut device, "raw:who", Object::default());
    device.driven.drive(vec![input])?;
    device.socket.elapse_by(120_000)?;
    sends(&mut device, "raw:who");
    device
        .driven
        .drive(vec![CoreInput::Network { online: true }])?;
    device.read(Read::User)?;
    device.wake().ok();
    device.read(Read::User)?;
    Ok((
        sends(&mut device, "raw:who"),
        told(device.driven.settled(call).as_ref()),
    ))
}

/// A hosted mutation asked while a push that failed untyped goes alone, unanswered until its
/// socket drops: the requests sent while it is alone, after it, and what the caller heard.
fn alone(pack: &str, program: &str, dir: &Path) -> Result<(usize, usize, String), String> {
    let mut device = signed(pack, program, dir)?;
    device.socket.fail(Some("spreads:seed"))?;
    let pushes = std::cell::Cell::new(0);
    let (_, input) = seed(&mut device);
    device.driven.drive(vec![input])?;
    device.socket.answering(&mut device.driven, &|frame| {
        let push = frame["udfPath"] == "_embedded/write/spreads:seed";
        pushes.set(pushes.get() + u32::from(push));
        push && pushes.get() > 1
    })?;
    if pushes.get() != 2 {
        return Err(format!("the push was sent {} times", pushes.get()));
    }
    sends(&mut device, MUTATION);
    let call = hosted(&mut device)?;
    device.socket.answering(&mut device.driven, &|_| false)?;
    let early = sends(&mut device, MUTATION);
    device.socket.fail(None)?;
    device
        .driven
        .drive(vec![CoreInput::Network { online: false }])?;
    device
        .driven
        .drive(vec![CoreInput::Network { online: true }])?;
    device.read(Read::User)?;
    Ok((
        early,
        sends(&mut device, MUTATION),
        told(device.driven.settled(call).as_ref()),
    ))
}

/// Answers `read`'s identity read as a deployment of another wire contract would.
fn apart(device: &mut Device, read: Read) -> Result<(), String> {
    let kept = device.holding(read)?;
    let other = kept
        .into_iter()
        .map(|input| match input {
            CoreInput::Frame { socket, text } => CoreInput::Frame {
                socket,
                text: text
                    .replace(r#""contractId":""#, r#""contractId":"x"#)
                    .into(),
            },
            input => input,
        })
        .collect();
    device.driven.drive(other)?;
    device.read(read)
}

/// A device one release apart and signed out: whether a hosted mutation of no provider is sent,
/// and what its caller and a hosted watch hear.
fn mismatched(
    pack: &str,
    program: &str,
    dir: &Path,
) -> Result<(usize, String, Vec<String>), String> {
    let mut device = Device::open(pack, program, dir)?;
    apart(&mut device, Read::User)?;
    sends(&mut device, MUTATION);
    let call = anyone(&mut device, MUTATION)?;
    watched(&mut device)?;
    device.read(Read::User)?;
    Ok((
        sends(&mut device, MUTATION),
        told(device.driven.settled(call).as_ref()),
        shows(&mut device),
    ))
}

/// A hosted mutation `ada` asks out of reach of a device one release apart, in reach again as
/// `bob`: whether it is sent, whether the store moved, and what the caller heard.
fn left_apart(pack: &str, program: &str, dir: &Path) -> Result<(usize, bool, String), String> {
    let mut device = Device::open(pack, program, dir)?;
    device.auth(Sourced::Opening)?;
    apart(&mut device, Read::User)?;
    let stood = device.driven.core.store_partition();
    device
        .driven
        .drive(vec![CoreInput::Network { online: false }])?;
    device.read(Read::User)?;
    sends(&mut device, MUTATION);
    let call = anyone(&mut device, MUTATION)?;
    device.read(Read::User)?;
    device.auth(Sourced::Again)?;
    device.read(Read::Other)?;
    device
        .driven
        .drive(vec![CoreInput::Network { online: true }])?;
    apart(&mut device, Read::Other)?;
    let moved = device.driven.core.store_partition() != stood;
    Ok((
        sends(&mut device, MUTATION),
        moved,
        told(device.driven.settled(call).as_ref()),
    ))
}

/// A hosted mutation asked while `ada`'s identity read is unanswered: the requests sent before
/// the answer, and what the caller heard.
fn unread(pack: &str, program: &str, dir: &Path) -> Result<(usize, String), String> {
    let mut device = signed(pack, program, dir)?;
    device.auth(Sourced::Again)?;
    let kept = device.holding(Read::User)?;
    sends(&mut device, MUTATION);
    let call = anyone(&mut device, MUTATION)?;
    device.read(Read::User)?;
    let early = sends(&mut device, MUTATION);
    device.driven.drive(kept)?;
    device.read(Read::User)?;
    // The mutation's transition went ahead of the identity read's, so the socket starts again.
    device.wake()?;
    device.read(Read::User)?;
    Ok((early, told(device.driven.settled(call).as_ref())))
}

/// A hosted mutation of `ada`'s waiting out of reach as `ada` is set again.
fn set_again(pack: &str, program: &str, dir: &Path) -> Result<(usize, String), String> {
    let mut device = signed(pack, program, dir)?;
    device
        .driven
        .drive(vec![CoreInput::Network { online: false }])?;
    device.read(Read::User)?;
    sends(&mut device, "raw:who");
    let call = anyone(&mut device, "raw:who")?;
    device.auth(Sourced::Again)?;
    device.read(Read::User)?;
    device
        .driven
        .drive(vec![CoreInput::Network { online: true }])?;
    device.read(Read::User)?;
    Ok((
        sends(&mut device, "raw:who"),
        told(device.driven.settled(call).as_ref()),
    ))
}

/// A hosted mutation asked under a `set` that another replaces before its token is read.
fn replaced_unread(pack: &str, program: &str, dir: &Path) -> Result<(usize, String), String> {
    let mut device = signed(pack, program, dir)?;
    device.auth(Sourced::Again)?;
    sends(&mut device, MUTATION);
    let call = anyone(&mut device, MUTATION)?;
    device.auth(Sourced::Again)?;
    device.read(Read::Other)?;
    Ok((
        sends(&mut device, MUTATION),
        told(device.driven.settled(call).as_ref()),
    ))
}

/// The last status reported while an action waits out of reach.
fn counted(pack: &str, program: &str, dir: &Path) -> Result<Option<(u32, u32, bool)>, String> {
    let mut device = signed(pack, program, dir)?;
    device
        .driven
        .drive(vec![CoreInput::Network { online: false }])?;
    device.read(Read::User)?;
    acted(&mut device)?;
    Ok(inflight(&device))
}

/// The account the device read from its token, and the one the deployment ran a call as.
fn claims(pack: &str, program: &str, dir: &Path) -> Result<(String, String), String> {
    let mut device = signed(pack, program, dir)?;
    let (call, input) = asked(&mut device, "raw:who", Object::default());
    device.driven.drive(vec![input])?;
    device.read(Read::User)?;
    let (issuer, subject) = device
        .driven
        .core
        .named_accounts()
        .pop()
        .ok_or("the device read no account")?;
    Ok((
        format!("{issuer}|{subject}"),
        told(device.driven.settled(call).as_ref()),
    ))
}

/// A device that signs in as `ada` and keeps back the answer to the forced refetch of her token
/// that follows: the device and the token read it owes.
fn refetching(pack: &str, program: &str, dir: &Path) -> Result<(Device, u32), String> {
    let mut device = Device::open(pack, program, dir)?;
    device.auth(Sourced::Opening)?;
    let mut kept = None;
    loop {
        device.socket.answer(&mut device.driven)?;
        let asked: Vec<(u32, bool)> = std::mem::take(device.driven.heard.get_or_insert_default())
            .into_iter()
            .filter_map(|effect| match effect {
                CoreEffect::Auth {
                    op,
                    force_refresh_token,
                    ..
                } => Some((op, force_refresh_token)),
                _ => None,
            })
            .collect();
        match asked[..] {
            [] => break,
            // The refetch of a token read from the provider's cache is asked alone.
            [(op, true)] => kept = Some(op),
            _ => {
                for (op, _) in asked {
                    device.driven.drive(vec![named(op, "ada")])?;
                }
            }
        }
    }
    let op = kept.ok_or("no forced refetch")?;
    std::mem::take(device.socket.heard.get_or_insert_default());
    Ok((device, op))
}

/// The token read `op` answered with `user`'s token.
fn named(op: u32, user: &str) -> CoreInput<'static> {
    CoreInput::Token {
        op,
        token: Some(super::paired::token(user)),
        failure: None,
    }
}

/// The `Authenticate`s and `raw:who` requests the core sent since the last count, an
/// `Authenticate` by whether it carries `ada`'s token, and whom the deployment ran those
/// requests as.
fn written(device: &mut Device) -> (Vec<String>, Vec<String>) {
    let ada = super::paired::token("ada");
    let (mut frames, mut requests, mut ran) = (Vec::new(), Vec::new(), Vec::new());
    let heard = std::mem::take(device.socket.heard.get_or_insert_default());
    for frame in heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
    {
        match frame["type"].as_str() {
            Some("Authenticate") if frame["value"] == ada.as_str() => {
                frames.push("Authenticate ada".to_owned());
            }
            Some("Authenticate") => frames.push("Authenticate not ada".to_owned()),
            Some("Mutation") if frame["udfPath"] == "raw:who" => {
                frames.push("Mutation raw:who".to_owned());
                requests.push(frame["requestId"].clone());
            }
            Some("MutationResponse") if requests.contains(&frame["requestId"]) => ran.extend(
                frame["result"]
                    .as_str()
                    .and_then(|result| result.rsplit('|').next())
                    .map(str::to_owned),
            ),
            _ => {}
        }
    }
    (frames, ran)
}

/// The frames sent, whom the deployment ran the mutation as, and what its caller heard.
type Written = Result<(Vec<String>, Vec<String>, String), String>;

/// `ada`'s mutation waiting out of reach as the refetch of her token answers `bob`'s, with no
/// `setAuth`, `turns` turns after the socket is opened.
fn refetched(pack: &str, program: &str, dir: &Path, turns: u32) -> Written {
    let (mut device, op) = refetching(pack, program, dir)?;
    device
        .driven
        .drive(vec![CoreInput::Network { online: false }])?;
    let call = anyone(&mut device, "raw:who")?;
    std::mem::take(device.socket.heard.get_or_insert_default());
    device
        .driven
        .drive(vec![CoreInput::Network { online: true }])?;
    device.driven.later = Some((turns, named(op, "bob")));
    device.socket.answer(&mut device.driven)?;
    let (frames, ran) = written(&mut device);
    Ok((frames, ran, told(device.driven.settled(call).as_ref())))
}

/// A hosted mutation written and unanswered, and a newer one handed as the network goes, the
/// `fail`th store read of that exchange failing once: the two requests as written once in reach.
fn regained(pack: &str, program: &str, dir: &Path, fail: u64) -> Result<Vec<String>, String> {
    let mut device = signed(pack, program, dir)?;
    anyone(&mut device, "raw:who")?;
    device
        .socket
        .answering(&mut device.driven, &|sent| sent["udfPath"] == "raw:who")?;
    let call = device.driven.next_call();
    let args = Value::Object(Object::from([
        ("run", Value::String("x".into())),
        ("n", Value::Float64(1.0)),
    ]));
    let request = request(CallKind::Mutation, MUTATION, &args);
    let armed = |read: Option<(u64, u64)>| {
        *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = read;
    };
    armed(Some((fail, 1)));
    let driven = device.driven.drive(vec![
        CoreInput::Call { call, request },
        CoreInput::Network { online: false },
    ]);
    armed(None);
    driven?;
    std::mem::take(device.socket.heard.get_or_insert_default());
    device
        .driven
        .drive(vec![CoreInput::Network { online: true }])?;
    device.read(Read::User)?;
    Ok(std::mem::take(device.socket.heard.get_or_insert_default())
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "Mutation")
        .filter_map(|frame| frame["udfPath"].as_str().map(str::to_owned))
        .filter(|path| path.starts_with("raw:"))
        .collect())
}

fn ordered(pack: &str, program: &str, dir: &Path) -> bool {
    let found: Vec<_> = (0..14)
        .map(|fail| regained(pack, program, &dir.join(format!("regained{fail}")), fail))
        .collect();
    gate(
        "switching: a mutation back from the queue goes behind an older one back from the socket",
        found.iter().all(|sent| {
            sent.as_ref()
                .is_ok_and(|sent| sent.first().is_some_and(|first| first == "raw:who"))
        }),
        &format!("written once in reach, by the read that failed: {found:?}").into(),
    )
}

fn queued_behind(pack: &str, program: &str, dir: &Path) -> bool {
    let behind = refetched(pack, program, &dir.join("behind"), 1);
    let ahead = refetched(pack, program, &dir.join("ahead"), 2);
    let pass = gate(
        "switching: a mutation is not written behind a token of another account",
        behind.as_ref().is_ok_and(|(frames, _, heard)| {
            frames[..] == ["Authenticate ada", "Authenticate not ada"] && heard == "Left"
        }),
        &format!("(sent, ran as, heard): {behind:?}").into(),
    );
    gate(
        "switching: a mutation written ahead of a token of another account runs as its own",
        ahead.as_ref().is_ok_and(|(frames, ran, _)| {
            frames[..]
                == [
                    "Authenticate ada",
                    "Mutation raw:who",
                    "Authenticate not ada",
                ]
                && ran[..] == ["session-ada"]
        }),
        &format!("(sent, ran as, heard): {ahead:?}").into(),
    ) && pass
}

fn handed(pack: &str, program: &str, dir: &Path) -> bool {
    let apart = left_apart(pack, program, &dir.join("apart"));
    let pass = gate(
        "switching: a hosted call of a device apart leaves with its account",
        apart == Ok((0, false, "Left".to_owned())),
        &format!("(sent, the store moved, heard): {apart:?}").into(),
    );
    let alone = alone(pack, program, &dir.join("alone"));
    let pass = gate(
        "switching: a mutation asked as a push goes alone is written once, after it",
        alone == Ok((0, 1, "value".to_owned())),
        &format!("(sent while alone, sent after, heard): {alone:?}").into(),
    ) && pass;
    let unread = unread(pack, program, &dir.join("unread"));
    let pass = gate(
        "switching: a hosted mutation is written while the identity is unread",
        unread == Ok((1, "value".to_owned())),
        &format!("(sent unread, heard): {unread:?}").into(),
    ) && pass;
    let again = set_again(pack, program, &dir.join("again"));
    let pass = gate(
        "switching: an account set again keeps its waiting mutation",
        again
            .as_ref()
            .is_ok_and(|(sent, ran)| *sent == 1 && ran.ends_with("|session-ada")),
        &format!("(sent, ran as): {again:?}").into(),
    ) && pass;
    let replaced = replaced_unread(pack, program, &dir.join("replaced"));
    let pass = gate(
        "switching: a mutation of a set replaced before its token was read is never sent",
        replaced == Ok((0, "Left".to_owned())),
        &format!("(sent, heard): {replaced:?}").into(),
    ) && pass;
    let lapsed = lapsed(pack, program, &dir.join("lapsed"));
    let pass = gate(
        "switching: a mutation waiting across a lapsed token runs as its account",
        lapsed
            .as_ref()
            .is_ok_and(|(_, ran)| ran.ends_with("|session-ada")),
        &format!("(sent, ran as): {lapsed:?}").into(),
    ) && pass;
    let counted = counted(pack, program, &dir.join("counted"));
    let pass = gate(
        "switching: an action waiting out of reach is counted in flight",
        counted == Ok(Some((0, 1, true))),
        &format!("(mutations, actions, the oldest named): {counted:?}").into(),
    ) && pass;
    let claims = claims(pack, program, &dir.join("claims"));
    let pass = gate(
        "switching: the account read from a token is the one a call runs as",
        claims.as_ref().is_ok_and(|(read, ran)| read == ran),
        &format!("(read from the token, ran as): {claims:?}").into(),
    ) && pass;
    let mismatch = mismatched(pack, program, &dir.join("mismatched"));
    gate(
        "switching: a hosted call of a device one release apart runs as online",
        mismatch
            .as_ref()
            .is_ok_and(|(sent, heard, _)| *sent == 1 && heard == "value"),
        &format!("(sent, heard, the watch shows): {mismatch:?}").into(),
    ) && pass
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
    let pass = handed(pack, program, dir) && pass;
    let pass = queued_behind(pack, program, dir) && pass;
    let pass = ordered(pack, program, dir) && pass;
    let pass = taken(pack, program, dir) && pass;
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
