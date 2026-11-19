//! Writes lost, misreported, stalled forever and applied twice, against `replicas.ts` played here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use remote::upload::RemoteUploadReply;
use remote::{Effect, Input, Operations, RemoteDriver, RemoteMutationOutcome, TickEvent};
use serde_json::Value as Json;
use storage::{
    EmbeddedStore, FileStoreInput, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite,
    Value,
};
use value::Object;

use super::driver::{open, prepare, store};
use crate::fixture::device::schema;

const ROUNDS: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Failing {
    Nothing,
    PostRefused,
    PostInternal,
    PostGarbled,
    PostForbidden,
    BindRefused,
    ReserveUntyped,
    BindUntyped,
    PostUnavailable,
    PostLost,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Throwing {
    Nothing,
    For(usize),
    Always,
    Timed(usize),
    TimedOnce(usize),
    TimedFor(usize),
    Conflicted,
}

enum Reply {
    Frame(String),
    Closed,
}

#[derive(Default)]
struct Replica {
    ready_through: i64,
    acked: i64,
    receipts: BTreeMap<i64, String>,
}

struct Played {
    replicas: BTreeMap<String, Replica>,
    applied: BTreeMap<String, usize>,
    told: BTreeMap<String, i64>,
    past: usize,
    spoil_past: Option<i64>,
    failing: Failing,
    throwing: Throwing,
    answers: usize,
    receipted: usize,
    threw: usize,
    batches: usize,
    reasons: Vec<String>,
    closed: usize,
    rolled: usize,
    posts: usize,
    hosted: usize,
    bound: BTreeMap<String, String>,
}

impl Played {
    fn new() -> Self {
        Self {
            replicas: BTreeMap::new(),
            applied: BTreeMap::new(),
            told: BTreeMap::new(),
            past: 0,
            spoil_past: None,
            failing: Failing::Nothing,
            throwing: Throwing::Nothing,
            answers: usize::MAX,
            receipted: 0,
            threw: 0,
            batches: 0,
            reasons: Vec::new(),
            closed: 0,
            rolled: 0,
            posts: 0,
            hosted: 0,
            bound: BTreeMap::new(),
        }
    }

    fn hosted(&mut self) -> String {
        self.hosted += 1;
        super::store::convex_id(800_000 + self.hosted)
    }

    fn mutation(request: u64, result: &str) -> String {
        format!(
            r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{result}}}"#
        )
    }

    fn untyped(request: u64) -> String {
        format!(
            r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"Server Error"}}"#
        )
    }

    fn timed(request: u64) -> String {
        format!(
            r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"Uncaught Error: Function execution timed out (maximum duration: 1s)"}}"#
        )
    }

    fn typed(request: u64, code: &str) -> String {
        format!(
            r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"Server Error","errorData":{{"code":"{code}","message":"no","extra":"held-elsewhere"}}}}"#
        )
    }

    fn answer(&mut self, frame: &Json) -> Option<Reply> {
        if frame["type"] == "ModifyQuerySet" {
            let read = frame["modifications"]
                .as_array()?
                .iter()
                .find(|add| add["args"][0]["request"]["kind"] == "identity")?;
            return Some(Reply::Frame(super::driver::moved_identity(
                read["queryId"].as_u64()?,
                frame["newVersion"].as_u64()?,
                false,
            )));
        }
        if frame["type"] != "Mutation" {
            return None;
        }
        let id = frame["requestId"].as_u64()?;
        let request = &frame["args"][0]["request"];
        if let Some(records) = request["records"].as_array()
            && self.throwing == Throwing::Conflicted
            && records.len() > 1
        {
            self.batches += 1;
            self.closed += 1;
            self.rolled += records.len();
            return Some(Reply::Closed);
        }
        Some(Reply::Frame(match request["kind"].as_str()? {
            "upload" if self.failing == Failing::ReserveUntyped => Self::untyped(id),
            "upload" => Self::mutation(id, r#"{"uploadUrl":"http://127.0.0.1:9/post"}"#),
            "uploaded" => match self.failing {
                Failing::BindRefused => Self::typed(id, "EMBEDDED_INVALID_ARGUMENT"),
                Failing::BindUntyped => Self::untyped(id),
                _ => {
                    let stored = request["storageId"].as_str()?.to_owned();
                    let local = request["localStorageId"].as_str()?.to_owned();
                    self.bound.insert(local, stored.clone());
                    Self::mutation(id, &format!(r#"{{"storageId":"{stored}"}}"#))
                }
            },
            "batch" => self.batch(id, request),
            "open" => Self::mutation(id, r#"{"fields":[]}"#),
            _ => Self::mutation(id, "null"),
        }))
    }

    fn carries(records: &[Json], at: usize) -> bool {
        records.iter().any(|record| {
            record.get("failed").is_none() && record["randomSeed"] == format!("m{at}").as_str()
        })
    }

    fn throws(&self, records: &[Json]) -> bool {
        match self.throwing {
            Throwing::Always => true,
            Throwing::For(at) => Self::carries(records, at),
            Throwing::Nothing
            | Throwing::Timed(_)
            | Throwing::TimedOnce(_)
            | Throwing::TimedFor(_)
            | Throwing::Conflicted => false,
        }
    }

    fn times(&mut self, records: &[Json]) -> bool {
        match self.throwing {
            Throwing::Timed(over) => records.len() > over,
            Throwing::TimedFor(at) => Self::carries(records, at),
            Throwing::TimedOnce(at) if Self::carries(records, at) => {
                self.throwing = Throwing::Nothing;
                true
            }
            Throwing::Nothing
            | Throwing::For(_)
            | Throwing::Always
            | Throwing::TimedOnce(_)
            | Throwing::Conflicted => false,
        }
    }

    fn batch(&mut self, id: u64, request: &Json) -> String {
        let empty = Vec::new();
        let records = request["records"].as_array().unwrap_or(&empty);
        self.batches += 1;
        if self.times(records) {
            self.threw += 1;
            return Self::timed(id);
        }
        if self.throws(records) {
            self.threw += 1;
            return Self::typed(id, "EMBEDDED_INVALID_ARGUMENT");
        }
        let replica = request["replicaId"].as_str().unwrap_or_default().to_owned();
        let acked = request["acked"].as_i64().unwrap_or(-1);
        let mut answers = Vec::with_capacity(records.len());
        let mut stopped = None;
        for record in records.iter().take(self.answers) {
            if let Some(through) = stopped {
                answers.push(format!(
                    r#"{{"outcome":"out-of-order","readyThrough":{through},"rows":[]}}"#
                ));
                continue;
            }
            let answer = self.record(&replica, acked, record, &mut stopped);
            answers.push(answer);
        }
        Self::mutation(
            id,
            &format!(r#"{{"answers":[{}],"room":8192}}"#, answers.join(",")),
        )
    }

    fn record(
        &mut self,
        name: &str,
        acked: i64,
        record: &Json,
        stopped: &mut Option<i64>,
    ) -> String {
        let counter = record["counter"].as_i64().unwrap_or(-1);
        let spoiled = self.spoil_past.is_some_and(|past| counter > past);
        let row = self.replicas.entry(name.to_owned()).or_insert(Replica {
            ready_through: -1,
            acked: -1,
            receipts: BTreeMap::new(),
        });
        let through = row.ready_through;
        if counter <= through {
            if let Some(receipt) = row.receipts.get(&counter) {
                let receipt = receipt.clone();
                self.receipted += 1;
                return receipt;
            }
            *stopped = Some(through);
            self.told.insert(name.to_owned(), through);
            return format!(r#"{{"outcome":"acked","readyThrough":{through},"rows":[]}}"#);
        }
        if counter != through + 1 {
            return format!(r#"{{"outcome":"out-of-order","readyThrough":{through},"rows":[]}}"#);
        }
        row.ready_through = counter;
        if acked > row.acked {
            row.acked = acked;
            row.receipts.retain(|held, _| *held > acked);
        }
        let seed = record["randomSeed"].as_str().unwrap_or_default().to_owned();
        if let Some(reason) = record.get("failed").and_then(Json::as_str) {
            self.reasons.push(reason.to_owned());
            let answer = format!(
                r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":{}}}}}"#,
                Json::from(reason)
            );
            if let Some(row) = self.replicas.get_mut(name) {
                row.receipts.insert(counter, answer.clone());
            }
            return answer;
        }
        let names_file = record["args"].to_string().contains("_storage|")
            && !self
                .bound
                .keys()
                .any(|local| record["args"].to_string().contains(&format!("\"{local}\"")));
        if names_file {
            let answer = format!(
                r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"no such file"}}}}"#
            );
            if let Some(row) = self.replicas.get_mut(name) {
                row.receipts.insert(counter, answer.clone());
            }
            return answer;
        }
        if self.told.contains_key(name) {
            self.past += 1;
        }
        *self.applied.entry(seed).or_default() += 1;
        let empty = Vec::new();
        let inserts = record["inserts"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .enumerate()
            .map(|(ordinal, _)| {
                let id = self.hosted();
                format!(r#"{{"ordinal":{ordinal},"table":"notes","id":"{id}"}}"#)
            })
            .collect::<Vec<_>>()
            .join(",");
        let answer = format!(
            r#"{{"outcome":"none","readyThrough":{counter},"rows":[],"effects":{{"inserts":[{inserts}],"schedules":[],"uploads":[],"revisions":[]}}}}"#
        );
        if let Some(row) = self.replicas.get_mut(name) {
            row.receipts.insert(counter, answer.clone());
        }
        if spoiled {
            self.spoil_past = None;
            return format!(
                r#"{{"outcome":"none","readyThrough":{counter},"rows":[],"effects":{{"inserts":[{{"ordinal":99,"table":"notes","id":"none"}}],"schedules":[],"uploads":[],"revisions":[]}}}}"#
            );
        }
        answer
    }

    fn post(&mut self) -> Result<RemoteUploadReply, String> {
        self.posts += 1;
        let reply = |status: u32, body: &str| {
            Ok(RemoteUploadReply {
                status,
                body: body.to_owned(),
            })
        };
        match self.failing {
            Failing::PostRefused => reply(
                400,
                r#"{"code":"InvalidStoreFileToken","message":"the token expired"}"#,
            ),
            Failing::PostInternal => reply(
                500,
                r#"{"code":"InternalServerError","message":"Your request couldn't be completed"}"#,
            ),
            Failing::PostGarbled => reply(200, "<html>sign in to the network</html>"),
            Failing::PostForbidden => reply(403, "<html>blocked by the network</html>"),
            Failing::PostUnavailable => reply(503, "unavailable"),
            Failing::PostLost => Err("socket closed".to_owned()),
            Failing::Nothing
            | Failing::BindRefused
            | Failing::BindUntyped
            | Failing::ReserveUntyped => {
                let stored = self.hosted();
                reply(200, &format!(r#"{{"storageId":"{stored}"}}"#))
            }
        }
    }

    fn twice(&self) -> u64 {
        count(self.applied.values().filter(|runs| **runs > 1).count())
    }
}

fn count(counted: usize) -> u64 {
    u64::try_from(counted).unwrap_or(u64::MAX)
}

#[derive(Default)]
struct Told {
    applied: BTreeSet<String>,
    refused: BTreeMap<String, &'static str>,
}

struct Device {
    driver: RemoteDriver,
    store: Arc<EmbeddedStore>,
    socket: Option<u32>,
    now: f64,
    told: Told,
    ended: Option<String>,
    fences: u64,
    image: Option<(String, String)>,
    taken: u64,
}

impl Device {
    fn open(store: Arc<EmbeddedStore>, entropy: [u8; 32]) -> Result<Self, String> {
        let driver = open(
            Arc::clone(&store),
            value::Entropy::new(entropy),
            Operations::default(),
        )?;
        let fences = store.wal().fences().map_err(|error| error.to_string())?;
        Ok(Self {
            driver,
            store,
            socket: None,
            now: 1.0,
            told: Told::default(),
            ended: None,
            fences,
            image: None,
            taken: 0,
        })
    }

    fn time(&self) -> value::Time {
        value::Time::decode(self.now, self.now).unwrap_or(value::Time::ZERO)
    }

    fn imaging(mut self, path: &str, copy: &str) -> Result<Self, String> {
        self.image = Some((path.to_owned(), copy.to_owned()));
        self.cut()?;
        Ok(self)
    }

    fn cut(&mut self) -> Result<(), String> {
        let Some((path, copy)) = &self.image else {
            return Ok(());
        };
        let fences = self
            .store
            .wal()
            .fences()
            .map_err(|error| error.to_string())?;
        if self.taken > 0 && fences == self.fences {
            return Ok(());
        }
        super::store::image(path, copy).map_err(|error| error.to_string())?;
        self.fences = fences;
        self.taken += 1;
        Ok(())
    }

    fn turn(&mut self, played: &mut Played) -> Result<(), String> {
        loop {
            let effects = self.driver.effects();
            if effects.is_empty() {
                return Ok(());
            }
            self.cut()?;
            for effect in effects {
                self.effect(effect, played)?;
            }
        }
    }

    fn effect(&mut self, effect: Effect, played: &mut Played) -> Result<(), String> {
        let now = self.time();
        match effect {
            Effect::Connect { socket, .. } => {
                self.socket = Some(socket);
                self.driver.input(
                    now,
                    Input::Connected {
                        socket,
                        result: Ok(()),
                    },
                );
            }
            Effect::Send { socket, .. } if self.socket != Some(socket) => {}
            Effect::Send { socket, frame } => {
                let frame: Json = serde_json::from_str(&frame).map_err(|e| e.to_string())?;
                match played.answer(&frame) {
                    Some(Reply::Frame(text)) => self.driver.input(
                        now,
                        Input::Frame {
                            socket,
                            text: &text,
                        },
                    ),
                    Some(Reply::Closed) => {
                        self.socket = None;
                        self.driver.input(
                            now,
                            Input::Closed {
                                socket,
                                reason: "OptimisticConcurrencyControlFailure".to_owned(),
                                code: Some(1013),
                            },
                        );
                    }
                    None => {}
                }
            }
            Effect::Upload { op, .. } => {
                let result = played.post();
                self.driver.input(now, Input::Uploaded { op, result });
            }
            Effect::Tick(tick) => {
                for event in tick.events {
                    if let TickEvent::Settlement(settled) = event {
                        match settled.outcome {
                            RemoteMutationOutcome::Applied => {
                                self.told.applied.insert(settled.mutation_id);
                            }
                            rejected @ RemoteMutationOutcome::Rejected(_) => {
                                self.told
                                    .refused
                                    .insert(settled.mutation_id, rejected.as_str());
                            }
                        }
                    }
                }
            }
            Effect::Ended(Err(exit)) => {
                self.ended = Some(format!("{}: {}", exit.code, exit.message));
            }
            _ => {}
        }
        Ok(())
    }

    fn clocks(&mut self, played: &mut Played, times: usize) -> Result<(), String> {
        for _ in 0..times {
            self.turn(played)?;
            let Some(wake) = self.driver.wake() else {
                continue;
            };
            if wake.cause != remote::Cause::Reconnect {
                continue;
            }
            self.now = self.now.max(wake.at) + 1.0;
            self.driver.due(self.time());
        }
        self.turn(played)
    }

    fn queued(&self) -> Result<u64, String> {
        self.store
            .remote()
            .pending()
            .read()
            .map(|pending| count(pending.mutations))
            .map_err(|error| error.to_string())
    }
}

fn put(store: &EmbeddedStore, at: usize, file: Option<&str>) -> Result<(), storage::StorageError> {
    let mut args = Object::new();
    if let Some(file) = file {
        args.insert("file", Value::String(file.to_owned()));
    }
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(args)),
        call: None,
        push: Some(RunPush {
            mutation_id: format!("m{at}"),
            function: "notes:add".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    let mut row = Object::new();
    row.insert("body", Value::String("x".to_owned()));
    store.run().write(
        &RunWrite::Insert {
            table: "notes".to_owned(),
            id: crate::fixture::minted("notes", at),
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        },
        &Value::Object(row).encode(),
    )?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn file(store: &EmbeddedStore) -> Result<String, storage::StorageError> {
    let id = crate::fixture::minted("_storage", 0);
    let stage = store.stage().open()?;
    store.stage().append(stage.stage, b"file bytes")?;
    store.file().write(
        stage.stage,
        FileStoreInput {
            storage_id: id.clone(),
            content_type: None,
            source: None,
            sha256: None,
            created_time: 0,
            updated_time: 0,
        },
    )?;
    Ok(id)
}

struct Durable {
    misreported: u64,
    twice: u64,
    stalled: u64,
    lost: u64,
    fences: u64,
    retired: u64,
    resent: u64,
}

#[expect(
    clippy::arc_with_non_send_sync,
    reason = "the store's held fields share their runs by `Rc`; a gate reaches its store on one thread"
)]
fn durable(dir: &Path, n: usize) -> Result<Durable, String> {
    let name = format!("durable-{n}");
    let (held, mut entropy) = store(dir, &name)?;
    prepare(&held, &schema()).map_err(|error| error.to_string())?;
    let path = dir.join(&name).join("store").to_string_lossy().into_owned();
    let copy_at = dir.join(format!("{name}-cut"));
    std::fs::create_dir_all(&copy_at).map_err(|error| error.to_string())?;
    let copy = copy_at.join("store").to_string_lossy().into_owned();
    for at in 0..n {
        put(&held, at, None).map_err(|error| error.to_string())?;
    }
    held.wal()
        .fence_write()
        .map_err(|error| error.to_string())?;
    let before = held.wal().fences().map_err(|error| error.to_string())?;
    let mut played = Played::new();
    played.answers = 8;
    let mut device = Device::open(Arc::clone(&held), entropy.read())?.imaging(&path, &copy)?;
    device.turn(&mut played)?;
    let fences = held.wal().fences().map_err(|error| error.to_string())? - before;
    let kept = played.replicas.values().map(|row| row.receipts.len()).sum();
    let retired = count(n).saturating_sub(count(kept));
    played.answers = usize::MAX;
    drop(device);
    drop(held);
    let inputs = crate::fixture::inputs::Inputs::open(&copy).map_err(|error| error.to_string())?;
    let mut entropy = value::Entropy::new(inputs.entropy);
    let reopened = Arc::new(
        EmbeddedStore::open(
            &copy,
            "",
            super::driver::SIGNED_OUT,
            entropy.read(),
            crate::KEY,
            value::Time::ZERO,
        )
        .map_err(|error| error.to_string())?,
    );
    prepare(&reopened, &schema()).map_err(|error| error.to_string())?;
    let mut device = Device::open(Arc::clone(&reopened), entropy.read())?;
    device.clocks(&mut played, ROUNDS)?;
    if let Some(code) = &device.ended {
        return Err(format!("the reopened driver ended: {code}"));
    }
    let misreported = count(device.told.refused.len());
    let stalled = device.queued()?;
    let lost = (0..n)
        .filter(|at| !played.applied.contains_key(&format!("m{at}")))
        .count();
    Ok(Durable {
        misreported,
        twice: played.twice(),
        stalled,
        lost: count(lost),
        fences,
        retired,
        resent: count(played.receipted),
    })
}

fn through(dir: &Path, n: usize) -> Result<(u64, u64, u64, u64), String> {
    let name = format!("through-{n}");
    let (held, mut entropy) = store(dir, &name)?;
    prepare(&held, &schema()).map_err(|error| error.to_string())?;
    for at in 0..n {
        put(&held, at, None).map_err(|error| error.to_string())?;
    }
    let replica = value::Hex::encode(&held.replica().id().map_err(|error| error.to_string())?);
    let mut played = Played::new();
    let settled = i64::try_from(n / 2).unwrap_or(0) - 1;
    let mut row = Replica {
        ready_through: settled,
        acked: settled - 1,
        receipts: BTreeMap::new(),
    };
    row.receipts.insert(
        settled,
        format!(
            r#"{{"outcome":"none","readyThrough":{settled},"rows":[],"effects":{{"inserts":[{{"ordinal":0,"table":"notes","id":"{}"}}],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
            played.hosted()
        ),
    );
    played.replicas.insert(replica, row);
    played.spoil_past = Some(settled);
    let mut device = Device::open(Arc::clone(&held), entropy.read())?;
    device.clocks(&mut played, 2)?;
    let ended = device.ended.is_some();
    let refused = std::mem::take(&mut device.told.refused);
    let applied = std::mem::take(&mut device.told.applied);
    drop(device);
    let mut device = Device::open(Arc::clone(&held), entropy.read())?;
    device.clocks(&mut played, ROUNDS)?;
    let stalled = device.queued()?;
    let lost = (0..n)
        .filter(|at| {
            let mutation = format!("m{at}");
            !played.applied.contains_key(&mutation)
                && !applied.contains(&mutation)
                && !refused.contains_key(&mutation)
                && !device.told.refused.contains_key(&mutation)
        })
        .count();
    let past = if ended { count(played.past) } else { 0 };
    Ok((past, played.twice(), stalled, count(lost)))
}

struct Uploaded {
    early: u64,
    stalled: u64,
    refused: u64,
    lost: u64,
    posts: u64,
    twice: u64,
}

fn uploading(dir: &Path, n: usize, failing: Failing, label: &str) -> Result<Uploaded, String> {
    let (held, mut entropy) = store(dir, &format!("uploading-{label}-{n}"))?;
    prepare(&held, &schema()).map_err(|error| error.to_string())?;
    let id = file(&held).map_err(|error| error.to_string())?;
    for at in 0..n {
        put(&held, at, (at == 0).then_some(id.as_str())).map_err(|error| error.to_string())?;
    }
    let mut played = Played::new();
    played.failing = failing;
    let mut device = Device::open(Arc::clone(&held), entropy.read())?;
    device.turn(&mut played)?;
    device.driver.input(
        device.time(),
        Input::Call {
            call: 2,
            command: remote::Command::Pull {
                local_progress: true,
            },
        },
    );
    device.clocks(&mut played, ROUNDS)?;
    let stalled = device.queued()?;
    let posts = count(played.posts);
    let early = count(n).saturating_sub(stalled);
    if matches!(
        failing,
        Failing::PostLost
            | Failing::PostUnavailable
            | Failing::PostGarbled
            | Failing::PostForbidden
    ) {
        played.failing = Failing::Nothing;
        device.clocks(&mut played, ROUNDS)?;
    }
    let settled = device.told.applied.len() + device.told.refused.len();
    Ok(Uploaded {
        early,
        stalled: device.queued()?,
        refused: count(device.told.refused.len()),
        lost: count(n).saturating_sub(count(settled)),
        posts,
        twice: played.twice(),
    })
}

struct Thrown {
    disclosed: u64,
    calls: u64,
    batches: u64,
    starts: u64,
    stalled: u64,
    refused: u64,
    applied: u64,
    ended: bool,
}

fn thrown(dir: &Path, n: usize, throwing: Throwing, label: &str) -> Result<Thrown, String> {
    let (held, mut entropy) = store(dir, &format!("thrown-{label}-{n}"))?;
    prepare(&held, &schema()).map_err(|error| error.to_string())?;
    for at in 0..n {
        put(&held, at, None).map_err(|error| error.to_string())?;
    }
    let mut played = Played::new();
    played.throwing = throwing;
    let mut device = Device::open(Arc::clone(&held), entropy.read())?;
    let mut ended = false;
    let mut starts = 0;
    let mut refused = BTreeSet::new();
    let mut applied = BTreeSet::new();
    for _ in 0..ROUNDS {
        starts += 1;
        device.clocks(&mut played, 4 * n.max(1))?;
        refused.extend(device.told.refused.keys().cloned());
        applied.extend(device.told.applied.iter().cloned());
        if device.ended.is_none() {
            break;
        }
        ended = true;
        device = Device::open(Arc::clone(&held), entropy.read())?;
    }
    let disclosed = played
        .reasons
        .iter()
        .filter(|reason| reason.contains("held-elsewhere"))
        .count();
    Ok(Thrown {
        disclosed: count(disclosed),
        calls: count(played.threw),
        batches: count(played.batches),
        starts,
        stalled: device.queued()?,
        refused: count(refused.len()),
        applied: count(applied.len()),
        ended,
    })
}

struct Conflicted {
    calls: u64,
    closed: u64,
    rolled: u64,
    applied: u64,
    twice: u64,
    refused: u64,
    stalled: u64,
    lost: u64,
    ended: bool,
}

/// docs/spec/sync/push.yaml, Closed
fn conflicted(dir: &Path, n: usize) -> Result<Conflicted, String> {
    let (held, mut entropy) = store(dir, &format!("conflicted-{n}"))?;
    prepare(&held, &schema()).map_err(|error| error.to_string())?;
    let mut played = Played::new();
    played.throwing = Throwing::Conflicted;
    let mut device = Device::open(Arc::clone(&held), entropy.read())?;
    device.turn(&mut played)?;
    for wave in 0..2 {
        for at in wave * n..(wave + 1) * n {
            put(&held, at, None).map_err(|error| error.to_string())?;
        }
        device.driver.input(
            device.time(),
            Input::Call {
                call: 2 + count(wave),
                command: remote::Command::Pull {
                    local_progress: true,
                },
            },
        );
        device.clocks(&mut played, 4 * n.max(1))?;
    }
    let lost = (0..2 * n)
        .filter(|at| {
            let mutation = format!("m{at}");
            !played.applied.contains_key(&mutation) && !device.told.refused.contains_key(&mutation)
        })
        .count();
    Ok(Conflicted {
        calls: count(played.batches),
        closed: count(played.closed),
        rolled: count(played.rolled),
        applied: count(played.applied.len()),
        twice: played.twice(),
        refused: count(device.told.refused.len()),
        stalled: device.queued()?,
        lost: count(lost),
        ended: device.ended.is_some(),
    })
}

fn conflicts(dir: &Path, n: usize) -> Result<bool, String> {
    let (small, large) = (conflicted(dir, n)?, conflicted(dir, 10 * n)?);
    let mut pass = true;
    let sizes = (2 * n as u64, 20 * n as u64);
    let mut line = |name: &str, unit: &str, counts: (u64, u64), bound: &str, holds: bool| {
        println!(
            "{}",
            super::gate("S5 conflicted", name, unit, sizes, counts, bound, holds)
        );
        pass &= holds;
    };
    for (name, counts) in [
        ("writes lost", (small.lost, large.lost)),
        ("writes applied twice", (small.twice, large.twice)),
        ("writes refused", (small.refused, large.refused)),
        ("writes stalled", (small.stalled, large.stalled)),
    ] {
        line(name, "writes", counts, "= 0", counts == (0, 0));
    }
    line(
        "writes applied",
        "writes",
        (small.applied, large.applied),
        "= n",
        (small.applied, large.applied) == sizes,
    );
    let log = |n: u64| u64::from(n.next_power_of_two().ilog2());
    let wave = |sizes: u64| sizes / 2;
    line(
        "calls closed on a conflict, each wave's halvings and each record's doubling",
        "calls",
        (small.closed, large.closed),
        "<= n + 2 log2 n",
        small.closed <= sizes.0 + 2 * log(wave(sizes.0))
            && large.closed <= sizes.1 + 2 * log(wave(sizes.1)),
    );
    line(
        "records a closed call carried, each wave's halvings and each record's doubling",
        "records",
        (small.rolled, large.rolled),
        "<= 4n",
        small.rolled <= 4 * sizes.0 && large.rolled <= 4 * sizes.1,
    );
    line(
        "calls",
        "calls",
        (small.calls, large.calls),
        "<= 2n + 2 log2 n",
        small.calls <= 2 * sizes.0 + 2 * log(wave(sizes.0))
            && large.calls <= 2 * sizes.1 + 2 * log(wave(sizes.1)),
    );
    line(
        "replication ended",
        "ended",
        (u64::from(small.ended), u64::from(large.ended)),
        "= 0",
        !small.ended && !large.ended,
    );
    Ok(pass)
}

fn durables(dir: &Path, n: usize) -> Result<bool, String> {
    let (small, large) = (durable(dir, n)?, durable(dir, 10 * n)?);
    let mut pass = super::none(
        "M1",
        "durable: writes misreported after a power cut",
        "writes",
        n as u64,
        small.misreported,
        large.misreported,
    );
    pass &= super::none(
        "M1",
        "durable: writes applied twice",
        "writes",
        n as u64,
        small.twice,
        large.twice,
    );
    pass &= super::none(
        "M1",
        "durable: writes stalled",
        "writes",
        n as u64,
        small.stalled,
        large.stalled,
    );
    pass &= super::none(
        "M1",
        "durable: writes lost",
        "writes",
        n as u64,
        small.lost,
        large.lost,
    );
    println!(
        "{}",
        super::gate(
            "M1",
            "durable: fences a run took, beside the store's first",
            "fences",
            (n as u64, 10 * n as u64),
            (small.fences, large.fences),
            "printed",
            true
        )
    );
    println!(
        "{}",
        super::gate(
            "M1",
            "durable: receipts the deployment retired",
            "receipts",
            (n as u64, 10 * n as u64),
            (small.retired, large.retired),
            "printed",
            true
        )
    );
    let resent = small.resent > 0 && large.resent > 0;
    println!(
        "{}",
        super::gate(
            "M1",
            "durable: records the cut took back, answered from their receipts",
            "records",
            (n as u64, 10 * n as u64),
            (small.resent, large.resent),
            "> 0",
            resent
        )
    );
    pass &= resent;
    Ok(pass)
}

fn throughs(dir: &Path, n: usize) -> Result<bool, String> {
    let (small, large) = (through(dir, n)?, through(dir, 10 * n)?);
    let mut pass = super::none(
        "D5",
        "through: records admitted past the reclaim under the old writer",
        "records",
        n as u64,
        small.0,
        large.0,
    );
    pass &= super::none(
        "D5",
        "through: writes applied twice",
        "writes",
        n as u64,
        small.1,
        large.1,
    );
    pass &= super::none(
        "D5",
        "through: writes stalled",
        "writes",
        n as u64,
        small.2,
        large.2,
    );
    pass &= super::none(
        "D5",
        "through: writes lost",
        "writes",
        n as u64,
        small.3,
        large.3,
    );
    Ok(pass)
}

fn uploads(dir: &Path, n: usize) -> Result<bool, String> {
    let mut pass = true;
    for (failing, label) in [
        (Failing::PostRefused, "post-refused"),
        (Failing::PostInternal, "post-500"),
        (Failing::BindRefused, "bind-refused"),
        (Failing::ReserveUntyped, "reserve-untyped"),
        (Failing::BindUntyped, "bind-untyped"),
    ] {
        let (small, large) = (
            uploading(dir, n, failing, label)?,
            uploading(dir, 10 * n, failing, label)?,
        );
        pass &= super::none(
            "S4",
            &format!("{label}: writes stalled"),
            "writes",
            n as u64,
            small.stalled,
            large.stalled,
        );
        pass &= super::none(
            "S4",
            &format!("{label}: writes lost"),
            "writes",
            n as u64,
            small.lost,
            large.lost,
        );
        pass &= super::none(
            "S4",
            &format!("{label}: writes applied twice"),
            "writes",
            n as u64,
            small.twice,
            large.twice,
        );
        let one = small.refused == 1 && large.refused == 1;
        println!(
            "{}",
            super::gate(
                "S4",
                &format!("{label}: writes refused"),
                "writes",
                (n as u64, 10 * n as u64),
                (small.refused, large.refused),
                "= 1",
                one
            )
        );
        pass &= one;
        let bounded = small.posts <= 2 && large.posts <= 2;
        println!(
            "{}",
            super::gate(
                "S4",
                &format!("{label}: POSTs"),
                "posts",
                (n as u64, 10 * n as u64),
                (small.posts, large.posts),
                "<= 2",
                bounded
            )
        );
        pass &= bounded;
    }
    Ok(pass)
}

fn outages(dir: &Path, n: usize) -> Result<bool, String> {
    let mut pass = true;
    for (failing, label) in [
        (Failing::PostUnavailable, "outage-503"),
        (Failing::PostLost, "outage-network"),
        (Failing::PostGarbled, "portal-200"),
        (Failing::PostForbidden, "proxy-403"),
    ] {
        let (small, large) = (
            uploading(dir, n, failing, label)?,
            uploading(dir, 10 * n, failing, label)?,
        );
        pass &= super::none(
            "S4",
            &format!("{label}: writes refused"),
            "writes",
            n as u64,
            small.refused,
            large.refused,
        );
        pass &= super::none(
            "S4",
            &format!("{label}: writes settled before the deployment answered"),
            "writes",
            n as u64,
            small.early,
            large.early,
        );
        pass &= super::none(
            "S4",
            &format!("{label}: writes stalled once it answers"),
            "writes",
            n as u64,
            small.stalled,
            large.stalled,
        );
        pass &= super::none(
            "S4",
            &format!("{label}: writes lost"),
            "writes",
            n as u64,
            small.lost,
            large.lost,
        );
    }
    Ok(pass)
}

fn throws(dir: &Path, n: usize) -> Result<bool, String> {
    let (small, large) = (
        thrown(dir, n, Throwing::For(n / 2), "record")?,
        thrown(dir, 10 * n, Throwing::For(5 * n), "record")?,
    );
    let mut pass = super::none(
        "S5",
        "record: writes stalled",
        "writes",
        n as u64,
        small.stalled,
        large.stalled,
    );
    let one = small.refused == 1 && large.refused == 1;
    println!(
        "{}",
        super::gate(
            "S5",
            "record: writes refused",
            "writes",
            (n as u64, 10 * n as u64),
            (small.refused, large.refused),
            "= 1",
            one
        )
    );
    pass &= one;
    pass &= super::none(
        "S5",
        "record: refusal reasons naming data beyond its code and message",
        "reasons",
        n as u64,
        small.disclosed,
        large.disclosed,
    );
    let rest = small.applied == n as u64 - 1 && large.applied == 10 * n as u64 - 1;
    println!(
        "{}",
        super::gate(
            "S5",
            "record: writes applied",
            "writes",
            (n as u64, 10 * n as u64),
            (small.applied, large.applied),
            "= n - 1",
            rest
        )
    );
    pass &= rest;
    let (small, large) = (
        thrown(dir, n, Throwing::Always, "call")?,
        thrown(dir, 10 * n, Throwing::Always, "call")?,
    );
    pass &= super::none(
        "S5",
        "call: writes refused",
        "writes",
        n as u64,
        small.refused,
        large.refused,
    );
    let per_start = |thrown: &Thrown| thrown.calls / thrown.starts.max(1);
    let halvings = |n: usize| u64::from(n.next_power_of_two().ilog2()) + 2;
    let bounded = per_start(&small) <= halvings(n) && per_start(&large) <= halvings(10 * n);
    println!(
        "{}",
        super::gate(
            "S5",
            "call: failed calls a start makes before replication ends",
            "calls",
            (n as u64, 10 * n as u64),
            (per_start(&small), per_start(&large)),
            "<= log2(n) + 2",
            bounded
        )
    );
    pass &= bounded;
    let ended = small.ended && large.ended;
    println!(
        "{}",
        super::gate(
            "S5",
            "call: replication ends with its code (1 ended)",
            "ended",
            (n as u64, 10 * n as u64),
            (u64::from(small.ended), u64::from(large.ended)),
            "= 1",
            ended
        )
    );
    Ok(pass && ended)
}

/// docs/spec/sync/push.yaml, Untyped
fn timeouts(dir: &Path, n: usize) -> Result<bool, String> {
    let mut pass = true;
    for (label, small, large, refused) in [
        ("batch", Throwing::Timed(8), Throwing::Timed(8), 0),
        (
            "once",
            Throwing::TimedOnce(n / 2),
            Throwing::TimedOnce(5 * n),
            0,
        ),
        (
            "record",
            Throwing::TimedFor(n / 2),
            Throwing::TimedFor(5 * n),
            1,
        ),
    ] {
        let (small, large) = (
            thrown(dir, n, small, &format!("timed-{label}"))?,
            thrown(dir, 10 * n, large, &format!("timed-{label}"))?,
        );
        let item = format!("S5 timed {label}");
        let sizes = (n as u64, 10 * n as u64);
        let mut line = |name: &str, unit: &str, counts: (u64, u64), bound: &str, holds: bool| {
            println!(
                "{}",
                super::gate(&item, name, unit, sizes, counts, bound, holds)
            );
            pass &= holds;
        };
        line(
            "writes stalled",
            "writes",
            (small.stalled, large.stalled),
            "= 0",
            small.stalled == 0 && large.stalled == 0,
        );
        line(
            "writes refused",
            "writes",
            (small.refused, large.refused),
            &format!("= {refused}"),
            small.refused == refused && large.refused == refused,
        );
        line(
            "writes applied",
            "writes",
            (small.applied, large.applied),
            &format!("= n - {refused}"),
            small.applied + refused == sizes.0 && large.applied + refused == sizes.1,
        );
        line(
            "calls failed",
            "calls",
            (small.calls, large.calls),
            "reported",
            true,
        );
        line(
            "calls",
            "calls",
            (small.batches, large.batches),
            "reported",
            true,
        );
        line(
            "replication ended",
            "ended",
            (u64::from(small.ended), u64::from(large.ended)),
            "= 0",
            !small.ended && !large.ended,
        );
    }
    Ok(pass)
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 64;
    let durable = durables(dir, n)?;
    let through = throughs(dir, n)?;
    let uploads = uploads(dir, n)? & outages(dir, n)?;
    let throws = throws(dir, n)? & timeouts(dir, n)?;
    let conflicts = conflicts(dir, n)?;
    Ok(durable && through && uploads && throws && conflicts)
}
