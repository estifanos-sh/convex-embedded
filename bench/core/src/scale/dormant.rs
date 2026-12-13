//! `dormant <pack> [dir]` (docs/spec/queries/watches.yaml, Upgraded): `n` rows held whole by a
//! `watch:window` page and withheld by `watch:body` pages, reopened with the window dormant: online
//! no body answer is the store's, offline each is, and a write of one row costs the store the
//! same at `n` and `10n` (docs/spec/queries/watches.yaml, Unreturned).

use bench_driver::scale::driver::TRACE;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Reply};
use kernel::Core;
use value::{Object, Value};

use super::device::{entropy, now, place, request};

const RUN: &str = "r";

struct Deployment {
    bodies: Vec<String>,
    version: (u64, u64),
    seen: u64,
    socket: u32,
    watching: BTreeMap<usize, (u64, serde_json::Value)>,
    holding: bool,
    held: Vec<serde_json::Value>,
    /// The next identity answer says the deployment's state moved back under the device
    /// (docs/spec/sync/drift.yaml, Diverged).
    diverge: bool,
    /// The counter of each record applied, in the order they arrived.
    counters: Vec<i64>,
    /// The host's key slots, kept across the store's reopens (docs/spec/runtime/kernel.yaml,
    /// Slotted).
    slots: BTreeMap<String, Vec<u8>>,
}

impl Deployment {
    fn new(n: usize) -> Self {
        Self {
            bodies: (0..n).map(|at| format!("{at}:old")).collect(),
            version: (0, 0),
            seen: 0,
            socket: 0,
            watching: BTreeMap::new(),
            holding: false,
            held: Vec::new(),
            diverge: false,
            counters: Vec::new(),
            slots: BTreeMap::new(),
        }
    }

    fn id(at: usize) -> String {
        super::store::convex_id(at)
    }

    fn fields(&self, at: usize) -> String {
        format!(
            r#"{{"_creationTime":{at},"run":"{RUN}","n":{at},"body":"{}"}}"#,
            self.bodies[at]
        )
    }

    fn window(&self) -> String {
        let (mut members, mut changes, mut result, mut spliced) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for at in 0..self.bodies.len() {
            let id = Self::id(at);
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{}}}"#,
                self.fields(at)
            ));
            result.push("null");
            spliced.push(format!(
                r#"{{"path":"/{at}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        format!(
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"w:{}"}}"#,
            members.join(","),
            changes.join(","),
            result.join(","),
            spliced.join(","),
            self.version.1
        )
    }

    fn body(&self, at: usize) -> String {
        let id = Self::id(at);
        format!(
            r#"{{"members":[[{{"table":"watch","rowId":"{id}"}}]],"changes":[["watch|{id}"]],"files":[],"result":"{}","resultRows":[],"withheld":true,"resultHash":"b:{at}:{}"}}"#,
            self.bodies[at], self.bodies[at]
        )
    }

    fn spanned(&self, span: &serde_json::Value) -> Result<serde_json::Value, String> {
        let page = match span["row"].as_u64().and_then(|at| usize::try_from(at).ok()) {
            Some(at) => self.body(at),
            None => self.window(),
        };
        serde_json::from_str(&page).map_err(|error| error.to_string())
    }

    fn answered(&self, request: &serde_json::Value) -> Result<String, String> {
        Ok(match request["kind"].as_str() {
            Some("open") => {
                let span = match Self::row(request) {
                    Some(at) => format!(r#"{{"at":0,"row":{at}}}"#),
                    None => r#"{"at":0,"window":true}"#.to_owned(),
                };
                let page =
                    self.spanned(&serde_json::from_str(&span).map_err(|e| e.to_string())?)?;
                format!(r#"{{"pages":[{page}],"spans":[{span}]}}"#)
            }
            Some("rerun") => {
                let mut span = request.clone();
                if let Some(span) = span.as_object_mut() {
                    for name in ["kind", "replicaId", "runtime", "known"] {
                        span.remove(name);
                    }
                }
                format!(
                    r#"{{"pages":[{}],"spans":[{span}]}}"#,
                    self.spanned(request)?
                )
            }
            _ => super::driver::fetched(&self.spanned(request)?, request)?,
        })
    }

    fn row(request: &serde_json::Value) -> Option<usize> {
        if request["functionName"] == "watch:window" || request["window"] == true {
            return None;
        }
        request["args"]["n"]
            .as_f64()
            .or_else(|| request["row"].as_f64())
            .and_then(row)
    }

    fn transition(&mut self, set: u64, updates: &[String]) -> String {
        let (start, ts) = self.version;
        let seen = std::mem::replace(&mut self.seen, ts + 1);
        self.version = (set, ts + 1);
        format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{start},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(seen),
            super::driver::timestamp(ts + 1),
            updates.join(",")
        )
    }

    fn reply(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    if add["type"] == "Remove" {
                        self.watching.retain(|_, (held, _)| *held != query);
                    }
                    if add["type"] != "Add" {
                        continue;
                    }
                    let request = &add["args"][0]["request"];
                    if request["kind"] == "identity" {
                        let diverged = if std::mem::take(&mut self.diverge) {
                            r#","diverged":true"#
                        } else {
                            ""
                        };
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"contractId":"{}","identityKey":"","identity":null,"epoch":{{"id":"e1","first":true}}{diverged},"deployment":{{"name":"d","region":null,"class":"s"}}}},"logLines":[]}}"#,
                            storage::CURRENT_WIRE_CONTRACT_ID
                        ));
                        continue;
                    }
                    if !matches!(request["kind"].as_str(), Some("open" | "rerun" | "rows")) {
                        continue;
                    }
                    if let Some(at) = Self::row(request) {
                        self.watching.insert(at, (query, request.clone()));
                    }
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                        self.answered(request)?
                    ));
                }
                Ok(vec![self.transition(new, &updates)])
            }
            Some("Mutation") if self.holding => {
                self.held.push(frame);
                Ok(Vec::new())
            }
            Some("Mutation") => Ok(self.applied(&frame)),
            _ => Ok(Vec::new()),
        }
    }

    fn inserted(&self, counter: i64, args: &serde_json::Value) -> String {
        let from = args["from"].as_f64().and_then(row).unwrap_or(0);
        let count = args["count"].as_f64().and_then(row).unwrap_or(0);
        let (mut inserts, mut rows) = (Vec::new(), Vec::new());
        for at in from..from + count {
            let id = Self::id(at);
            inserts.push(format!(r#""{id}""#));
            rows.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{}}}"#,
                self.fields(at)
            ));
        }
        format!(
            r#"{{"outcome":"none","readyThrough":{counter},"rows":[[{}]],"effects":{{"inserts":[[{}]],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
            rows.join(","),
            inserts.join(",")
        )
    }

    fn applied(&mut self, frame: &serde_json::Value) -> Vec<String> {
        let request = &frame["args"][0]["request"];
        let mut moved = Vec::new();
        let answers = request["records"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|record| {
                let counter = record["c"].as_i64().unwrap_or(-1);
                self.counters.push(counter);
                if record["n"] == "watch:seed" {
                    return self.inserted(counter, &record["a"]);
                }
                let Some(at) = record["a"]["n"]
                    .as_f64()
                    .and_then(row)
                    .filter(|at| *at < self.bodies.len())
                else {
                    return format!(
                        r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"refused"}}}}"#
                    );
                };
                self.bodies[at] = format!("{at}:deployed");
                moved.push(at);
                format!(
                    r#"{{"outcome":"none","readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
                )
            })
            .collect::<Vec<_>>();
        let mut texts = vec![format!(
            r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
            frame["requestId"].as_u64().unwrap_or(0),
            answers.join(","),
            super::driver::timestamp(self.version.1 + 1)
        )];
        let updates = moved
            .iter()
            .filter_map(|at| self.watching.get(at))
            .filter_map(|(query, request)| {
                self.answered(request).ok().map(|value| {
                    format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    )
                })
            })
            .collect::<Vec<_>>();
        let set = self.version.0;
        self.version.1 += 1;
        texts.push(self.transition(set, &updates));
        texts
    }
}

struct Device {
    core: Core,
    step: u32,
    call: u32,
    held: BTreeMap<u32, Vec<u8>>,
    shown: BTreeMap<u32, Vec<Option<String>>>,
    /// The core closed its socket: the wake it asks for is its reconnect backoff, which the host
    /// fires; the stand-in sends no pings, so a wake while a socket stands is never fired.
    closed: bool,
}

impl Device {
    fn open(
        db: &str,
        root: &str,
        deployment: &mut Deployment,
        online: bool,
    ) -> Result<Self, String> {
        deployment.version.0 = 0;
        deployment.seen = 0;
        let core = Core::open(
            db,
            "",
            "unauthenticated",
            entropy(),
            crate::KEY,
            now(1),
            std::sync::Arc::new(kernel::Inline),
        )
        .map_err(|error| error.to_string())?;
        let mut device = Self {
            core,
            step: 1,
            call: 0,
            held: BTreeMap::new(),
            shown: BTreeMap::new(),
            closed: false,
        };
        let install = device.next();
        let start = device.next();
        device.drive(
            vec![CoreInput::Install {
                call: install,
                root: root.to_owned(),
                files: Vec::new(),
                icu: None,
                key: None,
                cache: None,
            }],
            deployment,
        )?;
        let mut inputs = Vec::new();
        if !online {
            inputs.push(CoreInput::Network { online });
        }
        inputs.extend([
            CoreInput::Jobs { local: true },
            CoreInput::Start {
                call: start,
                options: super::device::remote_options(root)?,
            },
        ]);
        device.drive(inputs, deployment)?;
        Ok(device)
    }

    const fn next(&mut self) -> u32 {
        self.call += 1;
        self.call
    }

    fn drive(
        &mut self,
        mut inputs: Vec<CoreInput<'static>>,
        deployment: &mut Deployment,
    ) -> Result<(), String> {
        for _ in 0..100_000 {
            self.step += 1;
            let reply = self.core.run(now(self.step), std::mem::take(&mut inputs));
            let mut effects = Vec::new();
            let mut wake = None;
            let busy = Reply::decode(&reply, &mut |input| {
                let busy = input.bool()?;
                if input.bool()? {
                    wake = Some(input.f64()?);
                }
                while !input.rest().is_empty() {
                    effects.push(CoreEffect::decode(input)?);
                }
                Ok(busy)
            })
            .map_err(|failure| failure.message)?;
            for effect in effects {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.closed = false;
                        deployment.socket = socket;
                        deployment.version.0 = 0;
                        deployment.seen = 0;
                        deployment.watching.clear();
                        inputs.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    effect @ (CoreEffect::Slot { .. }
                    | CoreEffect::Fill { .. }
                    | CoreEffect::Empty { .. }
                    | CoreEffect::Mark { .. }) => {
                        super::device::answer(effect, &mut deployment.slots, &mut inputs);
                    }
                    CoreEffect::Close { socket } => {
                        self.closed = true;
                        inputs.push(CoreInput::Closed {
                            socket,
                            reason: String::new(),
                            code: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        for text in deployment.reply(&message)? {
                            inputs.push(CoreInput::Frame {
                                socket: deployment.socket,
                                text: text.into(),
                            });
                        }
                    }
                    CoreEffect::Publish {
                        watch,
                        subscribers,
                        answer,
                        edits,
                        puts,
                        ..
                    } => {
                        let value = match (answer, edits) {
                            (Some(CoreAnswer::Returned { value }), _) => Some(value),
                            (None, Some(edits)) => Some(
                                super::edited::apply(
                                    self.held.get(&watch).map_or(&[][..], Vec::as_slice),
                                    &edits,
                                    puts.as_deref().unwrap_or_default(),
                                )
                                .map_err(|refusal| refusal.expected.to_owned())?,
                            ),
                            _ => None,
                        };
                        let body = value.as_ref().and_then(|value| match Value::decode(value) {
                            Ok(Value::String(body)) => Some(body),
                            _ => None,
                        });
                        match value {
                            Some(value) => self.held.insert(watch, value),
                            None => self.held.remove(&watch),
                        };
                        for subscriber in subscribers {
                            self.shown.entry(subscriber).or_default().push(body.clone());
                        }
                    }
                    _ => {}
                }
            }
            if !busy && inputs.is_empty() {
                match wake.filter(|_| self.closed) {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "a wake a few seconds past the core's clock"
                    )]
                    Some(at) => self.step = self.step.max(at.ceil() as u32),
                    None => return Ok(()),
                }
            }
        }
        Err("the core never idled".to_owned())
    }

    fn watch(
        &mut self,
        watch: u32,
        name: &str,
        args: Vec<(&str, Value)>,
        deployment: &mut Deployment,
    ) -> Result<(), String> {
        let mut object = Object::new();
        object.insert("run", Value::String(RUN.to_owned()));
        for (name, value) in args {
            object.insert(name, value);
        }
        self.drive(
            vec![CoreInput::Watch {
                watch,
                provider: 0,
                request: request(CallKind::Query, name, &Value::Object(object)),
                hosted: true,
            }],
            deployment,
        )
    }

    fn bodies(&mut self, n: usize, deployment: &mut Deployment) -> Result<(), String> {
        for at in 0..n {
            self.watch(
                body_watch(at),
                "watch:body",
                vec![("n", Value::Float64(count(at)))],
                deployment,
            )?;
        }
        Ok(())
    }

    fn call(
        &mut self,
        name: &str,
        args: Vec<(&str, Value)>,
        deployment: &mut Deployment,
    ) -> Result<(), String> {
        let call = self.next();
        let mut object = Object::new();
        object.insert("run", Value::String(RUN.to_owned()));
        for (name, value) in args {
            object.insert(name, value);
        }
        self.drive(
            vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, name, &Value::Object(object)),
            }],
            deployment,
        )
    }

    fn bump(&mut self, at: usize, deployment: &mut Deployment) -> Result<(), String> {
        let call = self.next();
        let mut args = Object::new();
        args.insert("run", Value::String(RUN.to_owned()));
        args.insert("n", Value::Float64(count(at)));
        args.insert("body", Value::String(format!("{at}:mine")));
        self.drive(
            vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, "watch:bump", &Value::Object(args)),
            }],
            deployment,
        )
    }
}

fn row(n: f64) -> Option<usize> {
    format!("{n}").parse().ok()
}

fn count(at: usize) -> f64 {
    f64::from(u32::try_from(at).unwrap_or(u32::MAX))
}

fn body_watch(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX).saturating_add(2)
}

struct Counted {
    stand_ins: u64,
    unsettled: u64,
    work: u64,
    phases: [u64; 3],
    steps: u64,
    writes_ran: u64,
    named: Vec<String>,
}

fn seeded(db: &str, root: &str, n: usize, deployment: &mut Deployment) -> Result<(), String> {
    let mut device = Device::open(db, root, deployment, true)?;
    device.watch(
        1,
        "watch:window",
        vec![
            ("lo", Value::Float64(0.0)),
            ("hi", Value::Float64(count(n))),
        ],
        deployment,
    )?;
    device.bodies(n, deployment)?;
    let unanswered = (0..n)
        .filter(|at| {
            device
                .shown
                .get(&body_watch(*at))
                .and_then(|shown| shown.last().cloned().flatten())
                != Some(format!("{at}:old"))
        })
        .count();
    if unanswered > 0 {
        return Err(format!(
            "{unanswered} of {n} body watches never answered before the close"
        ));
    }
    device
        .core
        .close(now(device.step + 1))
        .map_err(|error| error.to_string())
}

fn reopened(pack: &str, dir: &Path, n: usize, online: bool) -> Result<Counted, String> {
    let path = dir.join(format!("dormant-{n}-{online}"));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let placed = place(pack, &path.join("pack"))?;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut deployment = Deployment::new(n);
    seeded(&db, &placed.root, n, &mut deployment)?;
    for (at, body) in deployment.bodies.iter_mut().enumerate() {
        *body = format!("{at}:new");
    }
    deployment.watching.clear();
    let mut device = Device::open(&db, &placed.root, &mut deployment, online)?;
    let before = device.core.store_operations();
    device.bodies(n, &mut deployment)?;
    let opened = device.core.store_operations() - before;
    deployment.holding = online;
    let ran = device.core.watch_runs();
    let stepped = device.core.store_steps();
    for at in 0..n {
        device.bump(at, &mut deployment)?;
    }
    let steps = device.core.store_steps() - stepped;
    let written = device.core.store_operations() - before - opened;
    let writes_ran = device.core.watch_runs() - ran;
    let mut stand_ins = 0;
    let mut named = Vec::new();
    let expected = |at: usize| {
        if online {
            format!("{at}:deployed")
        } else {
            format!("{at}:mine")
        }
    };
    if online {
        deployment.holding = false;
        for frame in std::mem::take(&mut deployment.held) {
            let texts = deployment.applied(&frame);
            let inputs = texts
                .into_iter()
                .map(|text| CoreInput::Frame {
                    socket: deployment.socket,
                    text: text.into(),
                })
                .collect();
            device.drive(inputs, &mut deployment)?;
        }
    }
    let work = device.core.store_operations() - before;
    let phases = [opened, written, work - opened - written];
    let mut unsettled = 0;
    for at in 0..n {
        let shown = device.shown.remove(&body_watch(at)).unwrap_or_default();
        let stale = if online {
            shown
                .iter()
                .flatten()
                .filter(|body| **body == format!("{at}:old") || **body == format!("{at}:mine"))
                .count()
        } else {
            shown
                .iter()
                .flatten()
                .filter(|body| **body == format!("{at}:new") || **body == format!("{at}:deployed"))
                .count()
        };
        stand_ins += u64::try_from(stale).unwrap_or(u64::MAX);
        let last = shown.last().cloned().flatten();
        if last.as_deref() != Some(expected(at).as_str()) {
            unsettled += 1;
        }
        if at == 0 {
            named.push(
                shown
                    .iter()
                    .map(|body| body.clone().unwrap_or_else(|| "loading".to_owned()))
                    .collect::<Vec<_>>()
                    .join(" > "),
            );
        }
    }
    Ok(Counted {
        stand_ins,
        unsettled,
        work,
        phases,
        steps,
        writes_ran,
        named,
    })
}

/// How many of `n` body watches drop the deployment's body offline once each withheld row's insert
/// settles to its hosted id while a move of it out of the run's reads is pending: a withheld watch
/// keeps answering the deployment's last answer offline rather than refusing
/// (docs/spec/queries/watches.yaml, Unreturned, Holds).
fn rekeyed(pack: &str, dir: &Path, n: usize) -> Result<u64, String> {
    let path = dir.join(format!("rekeyed-{n}"));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let placed = place(pack, &path.join("pack"))?;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut deployment = Deployment::new(n);
    let mut device = Device::open(&db, &placed.root, &mut deployment, true)?;
    device.bodies(n, &mut deployment)?;
    deployment.holding = true;
    device.call(
        "watch:seed",
        vec![
            ("count", Value::Float64(count(n))),
            ("bytes", Value::Float64(4.0)),
        ],
        &mut deployment,
    )?;
    for at in 0..n {
        device.call(
            "watch:move",
            vec![
                ("n", Value::Float64(count(at))),
                ("into", Value::String(RUN.to_owned())),
                ("to", Value::Float64(count(n + at))),
            ],
            &mut deployment,
        )?;
    }
    if deployment.held.is_empty() {
        return Err("the insert was never pushed".to_owned());
    }
    let frame = deployment.held.remove(0);
    let inputs = deployment
        .applied(&frame)
        .into_iter()
        .map(|text| CoreInput::Frame {
            socket: deployment.socket,
            text: text.into(),
        })
        .collect();
    device.drive(inputs, &mut deployment)?;
    device.drive(vec![CoreInput::Network { online: false }], &mut deployment)?;
    let dropped = (0..n)
        .filter(|at| {
            device
                .shown
                .get(&body_watch(*at))
                .and_then(|shown| shown.last().cloned().flatten())
                != Some(format!("{at}:old"))
        })
        .count();
    Ok(u64::try_from(dropped).unwrap_or(u64::MAX))
}

/// Whether the last of `n` body watches, each a withheld page no other page returns, never answers
/// the deployment's body once the store reopens online after the deployment wrote every body while
/// it was closed (docs/spec/sync/pages.yaml, CatchUp): the page's watch carries the write, which
/// lands it. Where `diverged`, the first identity answer of the reopen says the deployment's state
/// moved back under the device, which empties the store and opens it afresh before the watch
/// (docs/spec/sync/drift.yaml, Diverged).
fn restored(pack: &str, dir: &Path, n: usize, diverged: bool) -> Result<u64, String> {
    let path = dir.join(format!("restored-{n}-{diverged}"));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let placed = place(pack, &path.join("pack"))?;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut deployment = Deployment::new(n);
    let mut device = Device::open(&db, &placed.root, &mut deployment, true)?;
    device.bodies(n, &mut deployment)?;
    let last = n - 1;
    let shows = |device: &Device, at: usize, body: &str| {
        device
            .shown
            .get(&body_watch(at))
            .and_then(|shown| shown.last().cloned().flatten())
            == Some(format!("{at}:{body}"))
    };
    if !(0..n).all(|at| shows(&device, at, "old")) {
        return Err("a body watch never answered before the close".to_owned());
    }
    device.bump(0, &mut deployment)?;
    device
        .core
        .close(now(device.step + 1))
        .map_err(|error| error.to_string())?;
    deployment.watching.clear();
    for (at, body) in deployment.bodies.iter_mut().enumerate() {
        *body = format!("{at}:new");
    }
    deployment.diverge = diverged;
    let mut device = Device::open(&db, &placed.root, &mut deployment, true)?;
    device.watch(
        body_watch(last),
        "watch:body",
        vec![("n", Value::Float64(count(last)))],
        &mut deployment,
    )?;
    Ok(u64::from(!shows(&device, last, "new")))
}

/// How many of `n - 1` rows written offline, unsent when the store closed, the deployment never
/// holds once the store reopens online against a state restored to before them and its first
/// identity answer says the state moved back under the device: the reopen keeps its outbox, empties
/// the store and replays every unsent write (docs/spec/sync/drift.yaml, Diverged;
/// docs/spec/storage/outbox.md, Kept), so each lands and its row's body watch answers it. Row 0's
/// write landed before the close, so the store names an answered counter the restore took.
fn unsent(pack: &str, dir: &Path, n: usize) -> Result<(u64, Vec<i64>), String> {
    let path = dir.join(format!("unsent-{n}"));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let placed = place(pack, &path.join("pack"))?;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut deployment = Deployment::new(n);
    let mut device = Device::open(&db, &placed.root, &mut deployment, true)?;
    device.bodies(n, &mut deployment)?;
    device.bump(0, &mut deployment)?;
    if deployment.bodies[0] != "0:deployed" {
        return Err("row 0's write never landed before the close".to_owned());
    }
    device.drive(vec![CoreInput::Network { online: false }], &mut deployment)?;
    for at in 1..n {
        device.bump(at, &mut deployment)?;
    }
    device
        .core
        .close(now(device.step + 1))
        .map_err(|error| error.to_string())?;
    deployment.watching.clear();
    deployment.counters.clear();
    for (at, body) in deployment.bodies.iter_mut().enumerate() {
        *body = format!("{at}:new");
    }
    deployment.diverge = true;
    let mut device = Device::open(&db, &placed.root, &mut deployment, true)?;
    for at in 1..n {
        device.watch(
            body_watch(at),
            "watch:body",
            vec![("n", Value::Float64(count(at)))],
            &mut deployment,
        )?;
    }
    let lost = (1..n)
        .filter(|at| {
            deployment.bodies[*at] != format!("{at}:deployed")
                || device
                    .shown
                    .get(&body_watch(*at))
                    .and_then(|shown| shown.last().cloned().flatten())
                    != Some(format!("{at}:deployed"))
        })
        .count();
    Ok((
        u64::try_from(lost).unwrap_or(u64::MAX),
        std::mem::take(&mut deployment.counters),
    ))
}

fn unsent_gate(pack: &str, dir: &Path) -> bool {
    match (unsent(pack, dir, 2), unsent(pack, dir, 20)) {
        (Ok((small, at)), Ok((large, at_m))) => {
            let counters = |counters: &[i64]| {
                counters
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            super::none(
                "Diverged",
                "dormant restored unsent",
                &format!(
                    "unsent writes a diverged reopen never lands (counters the reopen pushed: {}; {})",
                    counters(&at),
                    counters(&at_m)
                ),
                2,
                small,
                large,
            )
        }
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("dormant restored unsent: {error}");
            false
        }
    }
}

fn restored_gate(pack: &str, dir: &Path) -> bool {
    let run = |n| Ok::<_, String>(restored(pack, dir, n, false)? + restored(pack, dir, n, true)?);
    match (run(2), run(20)) {
        (Ok(small), Ok(large)) => super::none(
            "CatchUp",
            "dormant restored online",
            "reopens (kept, diverged) whose body watch never answers the deployment's write",
            2,
            small,
            large,
        ),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("dormant restored: {error}");
            false
        }
    }
}

fn rekeyed_gate(pack: &str, dir: &Path) -> bool {
    match (rekeyed(pack, dir, 2), rekeyed(pack, dir, 20)) {
        (Ok(small), Ok(large)) => super::none(
            "Unreturned",
            "dormant rekeyed rows offline",
            "body watches dropping the deployment's body",
            2,
            small,
            large,
        ),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("dormant rekeyed: {error}");
            false
        }
    }
}

fn verdict(
    name: &str,
    unit: &str,
    n: u64,
    (small, large): (&Counted, &Counted),
    pick: impl Fn(&Counted) -> u64,
) -> bool {
    let named = format!(
        "{unit} (row 0: {}; {})",
        small.named.join(""),
        large.named.join("")
    );
    super::none("Upgraded", name, &named, n, pick(small), pick(large))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale dormant <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        std::path::PathBuf::from,
    );
    let n: u64 = 20;
    let sizes = [20, 200];
    let mut counted = Vec::new();
    for online in [true, false] {
        for size in sizes {
            match reopened(pack, &dir, size, online) {
                Ok(count) => counted.push(count),
                Err(error) => {
                    eprintln!("dormant {size} {online}: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    let [online_small, online_large, offline_small, offline_large] = &counted[..] else {
        return ExitCode::FAILURE;
    };
    let mut pass = verdict(
        "dormant stand-ins online",
        "answers of the store's body",
        n,
        (online_small, online_large),
        |counted| counted.stand_ins,
    );
    pass &= verdict(
        "dormant answers online",
        "watches not ending on the deployment's body",
        n,
        (online_small, online_large),
        |counted| counted.unsettled,
    );
    pass &= verdict(
        "dormant rows offline",
        "answers of a body the store does not hold",
        n,
        (offline_small, offline_large),
        |counted| counted.stand_ins + counted.unsettled,
    );
    let phased = |counted: &Counted| {
        format!(
            "open {}, writes {} over {} watch runs, settlements {}",
            counted.phases[0], counted.phases[1], counted.writes_ran, counted.phases[2]
        )
    };
    pass &= super::linear(
        "Upgraded",
        "dormant probe work",
        &format!(
            "store lookups and scans ({}; {}; offline {}; {})",
            phased(online_small),
            phased(online_large),
            phased(offline_small),
            phased(offline_large)
        ),
        n,
        online_small.work,
        online_large.work,
    );
    pass &= rekeyed_gate(pack, &dir);
    pass &= restored_gate(pack, &dir);
    pass &= unsent_gate(pack, &dir);
    let size = |small: bool| if small { n } else { 10 * n };
    for (name, unit, pick) in [
        (
            "store operations",
            "store lookups and scans",
            (|counted: &Counted| counted.phases[1]) as fn(&Counted) -> u64,
        ),
        ("scan steps", "entries stepped", |counted: &Counted| {
            counted.steps
        }),
    ] {
        for (online, small, large) in [
            ("online", online_small, online_large),
            ("offline", offline_small, offline_large),
        ] {
            pass &= super::flat(
                "Unreturned",
                &format!("dormant {name} per write {online}"),
                unit,
                n,
                pick(small) / size(true),
                pick(large) / size(false),
            );
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
