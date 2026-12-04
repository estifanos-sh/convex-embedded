//! `received <pack> <socket> [dir]`: the live `carry-plain` check (`packages/embedded/bench/carry.ts`)
//! in process, over the bench application's deployment behind one sync socket (`heavy.rs`): two
//! devices of one deployment both watch the run's sheet whole (`structured:held`); device A, cut,
//! places `TYPED` blocks and comes back, then places `TYPED` more with its network raised half-way,
//! while device B only receives. Judged after each frame B is handed: B never reads idle showing
//! fewer blocks than the last commit it was handed holds (docs/spec/sync/status.yaml, Idle); once
//! both are quiet, each device's watch and B's query call hold every block the deployment holds
//! (docs/spec/sync/pages.yaml, Watch; Principle 4). B is handed commits in five orders ([`Order`]).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const TYPED: u32 = 200;
const BATCH: u32 = 30;
const HELD: u32 = 1;
const A: u32 = 0;
const B: u32 = 1;

fn args(run: &str, content: Option<String>) -> Value {
    let mut object = Object::new();
    object.insert("run", Value::String(run.to_owned()));
    if let Some(content) = content {
        object.insert("content", Value::String(content));
    }
    Value::Object(object)
}

/// The blocks an answer of `structured:held` holds.
fn blocks(value: &Value) -> usize {
    match value.get("blocks") {
        Some(Value::Array(blocks)) => blocks.len(),
        _ => 0,
    }
}

fn shown(driven: &Driven) -> Option<usize> {
    driven
        .shown(HELD)
        .and_then(|bytes| Value::decode(bytes).ok())
        .map(|value| blocks(&value))
}

/// Whether the last status the core reported reads `online` with nothing queued.
fn idle(driven: &mut Driven, last: &mut bool) -> bool {
    for effect in driven.heard.replace(Vec::new()).into_iter().flatten() {
        if let CoreEffect::Status { status } = effect {
            *last = matches!(status.phase, ReplicationPhase::Online)
                && !status.queued
                && status.inflight_mutations == 0;
        }
    }
    *last
}

/// The blocks the deployment's own run of `structured:held` holds.
fn deployed(socket: &mut Socket, run: &str) -> Result<usize, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{
            "type": "Add",
            "queryId": 0,
            "udfPath": "structured:held",
            "args": [{ "run": run }],
        }],
    });
    let frames = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = frames
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    Ok(transition["modifications"][0]["value"]["blocks"]
        .as_array()
        .map_or(0, Vec::len))
}

struct Received {
    a: Option<usize>,
    b: Option<usize>,
    asked: usize,
    deployment: usize,
    b_idle: bool,
    pulls: u64,
    early: u32,
    short: Option<usize>,
    jobs: std::collections::BTreeMap<String, u64>,
}

impl Received {
    fn pass(&self) -> bool {
        let want = Some(self.deployment);
        self.a == want
            && self.b == want
            && self.asked == self.deployment
            && self.b_idle
            && self.early == 0
    }
}

#[derive(Clone, Copy)]
enum Order {
    /// B handed the newest commit only once A asks for nothing.
    Quiet,
    /// B handed the newest commit and one frame answered after each frame A's socket answers.
    Stepped,
    /// As `Stepped`, B's frame answered before it is handed the newest commit, so each
    /// re-subscription it sent crosses A's next commit.
    Crossed,
    /// As `Stepped`, one frame B sent always left on the wire, so B is handed each commit for
    /// the read its re-subscription on the wire replaces.
    Parted,
    /// As `Stepped`, A's socket answered only after every `BATCH`th block it places online, so
    /// its pushes carry many records and B is handed several commits in one transition.
    Batched,
}

impl Order {
    const fn name(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Stepped => "stepped",
            Self::Crossed => "crossed",
            Self::Parted => "parted",
            Self::Batched => "batched",
        }
    }
}

struct Pair {
    socket: Socket,
    a: Driven,
    b: Driven,
    order: Order,
    run: String,
    /// The blocks the deployment held at the last commit B was handed.
    want: usize,
    /// B's last status read idle.
    last: bool,
    /// Frames after which B read idle showing fewer blocks than the last commit it was handed.
    early: u32,
    /// The fewest blocks B showed while idle short of that commit.
    short: Option<usize>,
}

impl Pair {
    fn quiet_a(&mut self) -> Result<(), String> {
        self.socket.seat(A);
        if matches!(self.order, Order::Quiet) {
            self.socket.answer(&mut self.a)?;
            return self.quiet_b();
        }
        loop {
            self.socket.seat(A);
            if !self.socket.step(&mut self.a)? {
                return self.quiet_b();
            }
            self.socket.seat(B);
            match self.order {
                Order::Quiet | Order::Stepped | Order::Batched => {
                    self.moved()?;
                    self.step()?;
                }
                Order::Crossed => {
                    self.step()?;
                    self.moved()?;
                }
                Order::Parted => {
                    self.moved()?;
                    while self.b.wire.len() > 1 {
                        self.step()?;
                    }
                }
            }
        }
    }

    fn quiet_b(&mut self) -> Result<(), String> {
        self.socket.seat(B);
        self.moved()?;
        while self.step()? {}
        Ok(())
    }

    /// Hands B the newest commit, the deployment's blocks then the ones B owes.
    fn moved(&mut self) -> Result<(), String> {
        self.socket.moved(&mut self.b)?;
        self.want = deployed(&mut self.socket, &self.run)?;
        self.judge();
        Ok(())
    }

    fn step(&mut self) -> Result<bool, String> {
        let stepped = self.socket.step(&mut self.b)?;
        self.judge();
        Ok(stepped)
    }

    fn judge(&mut self) {
        let shown = shown(&self.b).unwrap_or(0);
        if idle(&mut self.b, &mut self.last) && shown < self.want {
            self.early += 1;
            self.short = Some(self.short.map_or(shown, |short| short.min(shown)));
        }
    }

    fn place(&mut self, run: &str, typed: &mut u32, online: bool) -> Result<(), String> {
        let content = format!("a{typed}");
        *typed += 1;
        self.a.call(
            CallKind::Mutation,
            "structured:place",
            &args(run, Some(content)),
        )?;
        if online && (!matches!(self.order, Order::Batched) || typed.is_multiple_of(BATCH)) {
            self.quiet_a()?;
        }
        Ok(())
    }

    fn network(&mut self, online: bool) -> Result<(), String> {
        self.a.drive(vec![CoreInput::Network { online }])?;
        self.socket.seat(A);
        self.socket.answer(&mut self.a).map(drop)
    }
}

fn received(pack: &str, program: &str, dir: &Path, order: Order) -> Result<Received, String> {
    let name = order.name();
    let run = format!("received-{name}");
    let a = Driven::apart(pack, &dir.join(format!("{name}-a")))?;
    let mut b = Driven::apart(pack, &dir.join(format!("{name}-b")))?;
    b.heard = Some(Vec::new());
    let mut pair = Pair {
        socket: Socket::open(program)?,
        a,
        b,
        order,
        run: run.clone(),
        want: 0,
        last: false,
        early: 0,
        short: None,
    };
    let ran = (|| -> Result<Received, String> {
        pair.socket.write(
            "structured:create",
            &serde_json::json!({ "run": run, "name": "" }),
        )?;
        for (seat, driven) in [(A, &mut pair.a), (B, &mut pair.b)] {
            pair.socket.seat(seat);
            driven.drive(vec![CoreInput::Watch {
                watch: HELD,
                provider: 0,
                request: request(CallKind::Query, "structured:held", &args(&run, None)),
                hosted: true,
            }])?;
            pair.socket.answer(driven)?;
        }
        let mut typed = 0;
        pair.network(false)?;
        for _ in 0..TYPED {
            pair.place(&run, &mut typed, false)?;
        }
        pair.network(true)?;
        pair.quiet_a()?;
        pair.network(false)?;
        for at in 0..TYPED {
            if at == TYPED / 2 {
                pair.network(true)?;
            }
            pair.place(&run, &mut typed, at >= TYPED / 2)?;
        }
        for _ in 0..3 {
            pair.quiet_a()?;
        }
        pair.socket.seat(B);
        let call = pair.b.next_call();
        pair.b.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Query, "structured:held", &args(&run, None)),
        }])?;
        pair.socket.answer(&mut pair.b)?;
        let asked = match pair.b.settled(call) {
            Some(CoreAnswer::Returned { value }) => Value::decode(&value)
                .map_err(|_| "an undecodable answer".to_owned())
                .map(|value| blocks(&value))?,
            answer => return Err(format!("b's query call answered {}", answer.is_some())),
        };
        let deployment = deployed(&mut pair.socket, &run)?;
        Ok(Received {
            a: shown(&pair.a),
            b: shown(&pair.b),
            asked,
            deployment,
            b_idle: idle(&mut pair.b, &mut pair.last),
            pulls: pair.socket.sent.get("pull rows").copied().unwrap_or(0),
            early: pair.early,
            short: pair.short,
            jobs: pair.socket.ran()?,
        })
    })();
    pair.socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale received <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/received"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for order in [
        Order::Quiet,
        Order::Stepped,
        Order::Crossed,
        Order::Parted,
        Order::Batched,
    ] {
        let line = match received(pack, program, &dir, order) {
            Ok(received) => {
                pass &= received.pass();
                serde_json::json!({
                    "gate": "a device that only receives holds every block the deployment holds",
                    "order": order.name(),
                    "typed": 2 * TYPED,
                    "deployment": received.deployment,
                    "a": received.a,
                    "b": received.b,
                    "b asked": received.asked,
                    "b idle": received.b_idle,
                    "pull rows": received.pulls,
                    "idle short": received.early,
                    "fewest shown idle": received.short,
                    "jobs": received.jobs,
                    "pass": received.pass(),
                })
            }
            Err(error) => {
                pass = false;
                serde_json::json!({ "gate": "received", "order": order.name(), "error": error, "pass": false })
            }
        };
        println!("gate {line}");
    }
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
