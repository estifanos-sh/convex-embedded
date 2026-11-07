//! The field rows of the driver entry: docs/spec/fields/log.yaml, `Followed`, `Feed`, `Seeded`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use remote::{ChangedRow, Command, Effect, Input, Operations, RemoteDriver, RemoteScope};
use remote::{RemoteSubscription, TickEvent};
use sequence::fold::{Fold, Op, Row};
use sequence::{Kind, Writer};
use storage::{EmbeddedStore, Value};
use value::Object;

use super::driver::Served;
use crate::fixture::device::schema;

const ROW: &str = "r0";
const CAP: &str = "00112233445566778899aabbccddeeff";
const BODY: &str = "hello";
const OPENS: usize = 64;

fn subscription(function: &str) -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: function.to_owned(),
        pull_args: Value::Object(Object::new()),
        result_cache_key: function.to_owned(),
        cursor: None,
        end: None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answers {
    Now,
    Withheld,
    Refused,
}

#[derive(Clone, Copy)]
struct Setup {
    answers: Answers,
    sealing: bool,
    count: usize,
    optional: bool,
    pages: u64,
    again: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            answers: Answers::Now,
            sealing: false,
            count: 1,
            optional: false,
            pages: 0,
            again: false,
        }
    }
}

const fn pull() -> Command {
    Command::Pull {
        local_progress: false,
    }
}

type Ended = Option<Result<(), String>>;

struct Played {
    driver: RemoteDriver,
    socket: u32,
    version: (u32, u64),
    answers: Answers,
    sealing: bool,
    count: usize,
    withheld: Vec<u64>,
    sealed: Vec<String>,
    rows: Vec<ChangedRow>,
    ended: Ended,
    served: Served,
    feeds: BTreeSet<u64>,
    seeds: usize,
    reads: usize,
    granted: BTreeSet<String>,
    again: bool,
    pushed: usize,
    log: Vec<String>,
    asked: BTreeMap<u64, usize>,
}

impl Played {
    fn carried(&self, function: &str) -> std::ops::Range<usize> {
        function
            .strip_prefix("notes:at")
            .and_then(|at| at.parse::<usize>().ok())
            .map_or(0..self.count, |at| at..at + 1)
    }

    /// What the log renders, which a row of a paged log carries as its value.
    fn body(&self) -> String {
        if self.log.is_empty() {
            BODY.to_owned()
        } else {
            "x".repeat(self.log.len())
        }
    }

    fn changes(&self, function: &str) -> String {
        let body = self.body();
        self.carried(function)
            .map(|at| {
                let id = format!("r{at}");
                if function == "notes:list" {
                    format!(
                        r#"{{"table":"notes","rowId":"{id}","fields":{{"_creationTime":{at}}}}}"#
                    )
                } else {
                    format!(
                        r#"{{"table":"notes","rowId":"{id}","fields":{{"_creationTime":{at},"body":"{body}"}},"caps":[{{"field":"body","cap":"{CAP}","upTo":0}}]}}"#
                    )
                }
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn page(&self, function: &str) -> String {
        let carried = self.carried(function);
        let members = carried
            .clone()
            .map(|at| format!(r#"{{"table":"notes","rowId":"r{at}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let rows = carried
            .clone()
            .map(|at| format!(r#"{{"path":"/page/{at}","table":"notes","rowId":"r{at}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let result = vec!["null"; carried.len()].join(",");
        format!(
            r#"{{"members":[{members}],"changes":[{}],"files":[],"result":{{"page":[{result}],"isDone":true,"continueCursor":"c"}},"resultRows":[{rows}],"resultHash":"{function}"}}"#,
            self.changes(function)
        )
    }

    fn feed(&mut self, text: &str) {
        self.driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket: self.socket,
                text,
            },
        );
    }

    fn call(&mut self, call: u64, command: Command) {
        self.driver
            .input(value::Time::ZERO, Input::Call { call, command });
    }

    fn drain(&mut self) -> Result<(), String> {
        loop {
            let mut frames = Vec::new();
            for effect in self.driver.effects() {
                match effect {
                    Effect::Send { frame, .. } => frames.push(frame),
                    Effect::Ended(ended) => {
                        self.ended = Some(ended.map_err(|exit| exit.message));
                    }
                    Effect::Tick(tick) => {
                        self.rows
                            .extend(tick.events.into_iter().filter_map(|event| match event {
                                TickEvent::Row(row) => Some(row),
                                _ => None,
                            }));
                    }
                    _ => {}
                }
            }
            if frames.is_empty() {
                return Ok(());
            }
            for frame in frames {
                self.answer(&frame)?;
            }
        }
    }

    fn transition(&mut self, updates: &[String]) {
        let (set, ts) = self.version;
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(ts),
            super::driver::timestamp(ts + 1),
            updates.join(",")
        );
        self.version = (set, ts + 1);
        self.feed(&text);
    }

    fn tail(&self, query: u64) -> String {
        let at = self.asked.get(&query).copied().unwrap_or(0);
        let (rows, cursor, more) = self.log.get(at).map_or_else(
            || (String::new(), "null".to_owned(), false),
            |row| {
                (
                    format!(r#"{{"row":{{"$bytes":"{row}"}}}}"#),
                    format!(r#"{{"ts":{},"seq":0}}"#, at + 1),
                    at + 1 < self.log.len(),
                )
            },
        );
        format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"tails":[{{"rows":[{rows}],"cursor":{cursor},"more":{more},"named":[]}}]}},"logLines":[]}}"#
        )
    }

    fn integer(number: &serde_json::Value) -> usize {
        let bytes = super::driver::unbase64(number["$integer"].as_str().unwrap_or(""));
        <[u8; 8]>::try_from(bytes.as_slice()).map_or(0, |bytes| {
            usize::try_from(i64::from_le_bytes(bytes)).unwrap_or(0)
        })
    }

    fn rotated(query: u64) -> String {
        format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"contractId":"{}","identityKey":"","identity":null,"epoch":{{"id":"rotated","first":false}},"deployment":{{"name":"d","region":null,"class":"s"}}}},"logLines":[]}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID
        )
    }

    /// docs/spec/sync/pages.yaml, Sealed
    fn foreign(query: u64) -> String {
        format!(
            r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"foreign","logLines":[],"errorData":{{"code":"EMBEDDED_PROTOCOL_MISMATCH","expected":["{}"],"message":"foreign"}}}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID
        )
    }

    fn answer(&mut self, frame: &str) -> Result<(), String> {
        let frame: serde_json::Value = serde_json::from_str(frame).map_err(|e| e.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = u32::try_from(frame["newVersion"].as_u64().unwrap_or(0)).unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    let request = &add["args"][0]["request"];
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    if add["type"] == "Remove" {
                        self.feeds.remove(&query);
                        self.withheld.retain(|held| *held != query);
                    }
                    if add["type"] != "Add" {
                        continue;
                    }
                    if request["kind"] == "rows" && self.answers == Answers::Refused {
                        updates.push(Self::foreign(query));
                        continue;
                    }
                    if request["kind"] == "identity" && self.answers == Answers::Refused {
                        updates.push(Self::rotated(query));
                    }
                    if request["kind"] == "feed" {
                        self.feeds.insert(query);
                        self.reads += 1;
                        let cursor = &request["fields"][0]["cursor"]["ts"];
                        self.asked.insert(query, Self::integer(cursor));
                        if self.answers == Answers::Refused {
                            updates.push(format!(
                                r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"refused","logLines":[],"errorData":{{"code":"EMBEDDED_INVALID_ARGUMENT","refusal":"capabilityForeign","message":"refused"}}}}"#
                            ));
                        } else if self.answers == Answers::Withheld {
                            self.withheld.push(query);
                        } else {
                            updates.push(self.tail(query));
                        }
                    }
                    if let Some(answer) = self.served.answer(query, request) {
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                            answer?
                        ));
                    }
                    if request["kind"] != "open" {
                        continue;
                    }
                    let function = request["functionName"].as_str().unwrap_or("");
                    let value = format!(
                        r#"{{"pages":[{}],"spans":[{{"at":0,"query":"{function}","args":{}}}]}}"#,
                        self.page(function),
                        request["args"]
                    );
                    self.served.stand(query, &value);
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    ));
                }
                let (set, ts) = self.version;
                let text = format!(
                    r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
                    super::driver::timestamp(ts),
                    super::driver::timestamp(ts + 1),
                    updates.join(",")
                );
                self.version = (new, ts + 1);
                self.feed(&text);
            }
            Some("Mutation") => {
                let request = &frame["args"][0]["request"];
                let id = frame["requestId"].as_u64().unwrap_or(0);
                if request["kind"] == "open" {
                    self.seeds += request["fields"].as_array().map_or(0, Vec::len);
                    if self.sealing {
                        self.sealed.push(frame.to_string());
                        return Ok(());
                    }
                    if self.seeds > OPENS {
                        return Ok(());
                    }
                }
                if request["kind"] == "batch" && self.again {
                    self.pushed += 1;
                    return Ok(());
                }
                let result = match request["kind"].as_str() {
                    Some("open") => self.seeded(request),
                    Some("batch") => r#"{"answers":[],"room":8192}"#.to_owned(),
                    _ => "{}".to_owned(),
                };
                self.feed(&format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}}}"#
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded: a started field's `open` keeps naming its bound.
    fn seeded(&mut self, request: &serde_json::Value) -> String {
        let granted = request["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| {
                let name = storage::reference(
                    field["table"].as_str().unwrap_or(""),
                    field["rowId"].as_str().unwrap_or(""),
                    field["field"].as_str().unwrap_or(""),
                );
                let up_to = Self::integer(&field["upTo"]);
                (self.granted.insert(name.clone()) || self.again)
                    .then(|| format!(r#"{{"field":"{name}","cap":"{CAP}","upTo":{up_to}}}"#))
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(r#"{{"fields":[{granted}]}}"#)
    }

    fn release(&mut self) -> Result<(), String> {
        self.answers = Answers::Now;
        let updates = std::mem::take(&mut self.withheld)
            .into_iter()
            .map(|query| self.tail(query))
            .collect::<Vec<_>>();
        if !updates.is_empty() {
            self.transition(&updates);
        }
        self.drain()
    }

    fn followed(&self) -> usize {
        self.feeds.len()
    }

    fn moves(&mut self) -> (usize, usize) {
        let rows = std::mem::take(&mut self.rows);
        let whole = rows.iter().filter(|row| row.fields.is_empty()).count();
        (whole, rows.len() - whole)
    }

    fn named(&mut self) -> bool {
        std::mem::take(&mut self.rows)
            .iter()
            .any(|row| row.table == "notes" && row.id == ROW)
    }

    fn open(
        dir: &Path,
        name: &str,
        setup: Setup,
        functions: &[&str],
    ) -> Result<(Self, Arc<EmbeddedStore>), String> {
        let (store, mut entropy) = fresh(dir, name, setup)?;
        Self::over(store, &mut entropy, setup, functions)
    }

    fn over(
        store: Arc<EmbeddedStore>,
        entropy: &mut value::Entropy,
        setup: Setup,
        functions: &[&str],
    ) -> Result<(Self, Arc<EmbeddedStore>), String> {
        let reader = Arc::clone(&store);
        let mut driver = super::driver::open(
            store,
            value::Entropy::new(entropy.read()),
            Operations::default(),
        )?;
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 1,
                command: scope(functions, &[]),
            },
        );
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 2,
                command: pull(),
            },
        );
        let socket =
            super::driver::connected(&driver.effects()).ok_or("the driver asked for no socket")?;
        driver.input(
            value::Time::ZERO,
            Input::Connected {
                socket,
                result: Ok(()),
            },
        );
        let mut played = Self {
            driver,
            socket,
            version: (0, 0),
            answers: setup.answers,
            sealing: setup.sealing,
            count: setup.count,
            withheld: Vec::new(),
            sealed: Vec::new(),
            rows: Vec::new(),
            ended: None,
            served: Served::default(),
            feeds: BTreeSet::new(),
            seeds: 0,
            reads: 0,
            granted: BTreeSet::new(),
            again: setup.again,
            pushed: 0,
            log: rows(setup.pages)?,
            asked: BTreeMap::new(),
        };
        played.drain()?;
        Ok((played, reader))
    }

    fn scoped(&mut self, call: u64, scope: Command) -> Result<(), String> {
        self.call(call, scope);
        self.call(call + 1, pull());
        self.drain()
    }
}

fn rows(count: u64) -> Result<Vec<String>, String> {
    let writer = Writer::deployment();
    let mut log = Fold::new(Kind::Text, Fold::TOP);
    let mut clock = 1;
    let mut text = String::new();
    let mut rows = Vec::new();
    for counter in 1..=count {
        text.push('x');
        let frontier = log.frontier();
        let ops = log
            .write(
                None,
                (&writer, counter),
                (&writer, clock),
                &Value::String(text.clone()),
            )
            .map_err(|error| error.to_string())?;
        clock += ops.iter().map(Op::minted).sum::<u64>();
        log.settle(&writer, counter, counter)
            .map_err(|error| error.to_string())?;
        let row = Row {
            writer,
            counter,
            stamp: counter,
            frontier,
            ops,
        };
        rows.push(super::driver::base64(&row.encode()));
    }
    Ok(rows)
}

fn fresh(
    dir: &Path,
    name: &str,
    setup: Setup,
) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let (store, entropy) = super::driver::store(dir, name)?;
    let mut schema = schema();
    for table in &mut schema.tables {
        let mut def = (**table).clone();
        for field in &mut def.merge_fields {
            field.optional = setup.optional;
        }
        *table = Arc::new(def);
    }
    super::driver::prepare(&store, &schema).map_err(|error| error.to_string())?;
    Ok((store, entropy))
}

fn read(store: &EmbeddedStore) -> Result<&'static str, String> {
    let image = store
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    if image.is_none() {
        return Ok("absent");
    }
    Ok(if image.is_some_and(|row| row.get("body").is_some()) {
        "readable"
    } else {
        "pending"
    })
}

fn leave(function: &str) -> Command {
    Command::Scope(RemoteScope {
        leave: vec![subscription(function)],
        ..RemoteScope::default()
    })
}

fn scope(hold: &[&str], release: &[&str]) -> Command {
    Command::Scope(RemoteScope {
        hold: hold.iter().map(|function| subscription(function)).collect(),
        release: release
            .iter()
            .map(|function| subscription(function))
            .collect(),
        leave: Vec::new(),
    })
}

/// docs/spec/fields/log.yaml, Followed
fn reopen(dir: &Path) -> Result<([&'static str; 4], [bool; 2], usize), String> {
    let (mut played, reader) = Played::open(dir, "reopened", Setup::default(), &["notes:list"])?;
    let manifest = read(&reader)?;
    played.rows.clear();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    let opened = read(&reader)?;
    let landed = played.named();
    played.scoped(5, scope(&[], &["notes:get"]))?;
    let closed = read(&reader)?;
    played.rows.clear();
    played.scoped(7, scope(&["notes:get"], &[]))?;
    let reopened = read(&reader)?;
    let whole = played
        .rows
        .iter()
        .filter(|row| row.fields.is_empty())
        .count();
    Ok((
        [manifest, opened, closed, reopened],
        [landed, played.named()],
        whole,
    ))
}

fn started(dir: &Path) -> Result<(usize, usize), String> {
    let setup = Setup {
        optional: true,
        ..Setup::default()
    };
    let (mut played, _reader) = Played::open(dir, "started", setup, &["notes:list"])?;
    played.rows.clear();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    Ok(played.moves())
}

fn landed(dir: &Path, count: usize, optional: bool) -> Result<[(u64, usize); 2], String> {
    let setup = Setup {
        count,
        optional,
        ..Setup::default()
    };
    let (mut played, reader) =
        Played::open(dir, &format!("landed-{count}-{optional}"), setup, &[])?;
    let operations = || reader.maintenance().counters().operations;
    let before = operations();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    let first = (operations() - before, played.moves().0);
    let before = operations();
    played.scoped(5, scope(&["notes:one"], &[]))?;
    Ok([first, (operations() - before, played.moves().0)])
}

/// docs/spec/sync/auth/switch.yaml, Ends
fn moved(dir: &Path) -> Result<(Ended, &'static str), String> {
    let (mut played, reader) = Played::open(dir, "moved", Setup::default(), &["notes:list"])?;
    let manifest = read(&reader)?;
    let identity = value::Value::Object(Object::from_iter([(
        "tokenIdentifier".to_owned(),
        value::Value::String("signed".to_owned()),
    )]));
    reader
        .identity()
        .write("user|signed", Some(&identity))
        .map_err(|error| error.to_string())?;
    played.call(3, pull());
    played.drain()?;
    Ok((played.ended, manifest))
}

/// A first write of the row's field, the one thing that follows it (docs/spec/fields/log.yaml,
/// Followed), and the turn that reads its feed.
fn written(
    played: &mut Played,
    store: &EmbeddedStore,
    id: &str,
    value: &str,
) -> Result<(), String> {
    super::lacked::put(store, id, ROW, value)?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()
}

/// docs/spec/fields/log.yaml, Unrendered.
fn paged(
    dir: &Path,
    pages: u64,
    left: bool,
) -> Result<(usize, &'static str, usize, usize, u64), String> {
    let setup = Setup {
        answers: if left {
            Answers::Withheld
        } else {
            Answers::Now
        },
        pages,
        again: true,
        ..Setup::default()
    };
    let (mut played, reader) =
        Played::open(dir, &format!("paged-{pages}-{left}"), setup, &["notes:get"])?;
    let operations = || reader.maintenance().counters().operations;
    let before = operations();
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    if left {
        played.scoped(5, leave("notes:get"))?;
        played.release()?;
    }
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let rendered = match image {
        Some(Value::Object(row)) => match row.get("body") {
            Some(Value::String(body)) => body.len(),
            _ => 0,
        },
        _ => 0,
    };
    let answer = read(&reader)?;
    Ok((
        played.reads,
        answer,
        rendered,
        played.followed(),
        operations() - before,
    ))
}

fn paged_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for left in [false, true] {
        let (few, many) = (3_u64, 30_u64);
        let small = paged(dir, few, left)?;
        let large = paged(dir, many, left)?;
        let shape = if left { "left" } else { "watched" };
        println!(
            "H1 paged, {shape}: {few} pages, {} reads, {} store operations ({} a page), a read finds {}, {} characters; {many} pages, {} reads, {} store operations ({} a page), a read finds {}, {} characters",
            small.0,
            small.4,
            small.4 / few,
            small.1,
            small.2,
            large.0,
            large.4,
            large.4 / many,
            large.1,
            large.2,
        );
        for (name, unit, shown, expected, pass) in [
            (
                "feed reads sent, a read a page",
                "feed reads",
                (small.0, large.0),
                "= pages",
                small.0 as u64 == few && large.0 as u64 == many,
            ),
            (
                "a run reads the field its write landed on",
                "characters rendered",
                (small.2, large.2),
                "= pages + 1",
                small.2 as u64 == few + 1 && large.2 as u64 == many + 1 && large.1 == "readable",
            ),
            (
                "reads on the wire once it answered no more, its record unanswered",
                "feed reads on the wire",
                (small.3, large.3),
                "= 1",
                small.3 == 1 && large.3 == 1,
            ),
        ] {
            println!(
                "{}",
                super::gate(
                    "H1",
                    &format!("paged, {shape}: {name}"),
                    unit,
                    (few, many),
                    shown,
                    expected,
                    pass
                )
            );
            held &= pass;
        }
    }
    Ok(held)
}

/// docs/spec/fields/log.yaml, Seeded.
fn opens(dir: &Path) -> Result<(usize, usize, u64, usize), String> {
    let setup = Setup {
        again: true,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "opens", setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "written")?;
    let asked = played.seeds;
    written(&mut played, &reader, "m2", "again")?;
    Ok((asked, played.seeds, reader.fields().let_go(), played.pushed))
}

fn opens_gate(dir: &Path) -> Result<bool, String> {
    let (asked, again, went, pushed) = opens(dir)?;
    println!(
        "H1 opens: {asked} fields opened by a first write, {again} once a second stood on it, {went} let go, {pushed} pushes"
    );
    let mut held = true;
    for (name, unit, shown, expected, pass) in [
        (
            "a started field with no row under the bound: a first write opens it",
            "fields opened",
            asked,
            "= 1",
            asked == 1,
        ),
        (
            "no log reaches the value: let go at head, a second write opens nothing",
            "fields let go",
            usize::try_from(went).unwrap_or(0),
            "= 1",
            went == 1 && again == asked && pushed == 1,
        ),
    ] {
        println!(
            "{}",
            super::gate("H1", name, unit, (1, 1), (shown, shown), expected, pass)
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/sync/drift.yaml, Rotated
fn rotated(dir: &Path) -> Result<(usize, Ended), String> {
    let (store, mut entropy) = fresh(dir, "rotated", Setup::default())?;
    let setup = Setup {
        answers: Answers::Withheld,
        ..Setup::default()
    };
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "written")?;
    let Played { driver, .. } = played;
    drop(driver.retire());
    let setup = Setup {
        answers: Answers::Refused,
        ..Setup::default()
    };
    let (mut played, _) = Played::over(reader, &mut entropy, setup, &["notes:get"])?;
    played.call(3, pull());
    played.drain()?;
    played.call(4, Command::Identity);
    played.drain()?;
    Ok((played.reads, played.ended))
}

fn rotated_gate(dir: &Path) -> Result<bool, String> {
    let (refused, ended) = rotated(dir)?;
    let reset = matches!(&ended, Some(Err(why)) if why.contains("reset"));
    println!("H1 rotated: {refused} feed reads refused, the epoch ended the driver: {reset}");
    let pass = refused == 1 && reset;
    println!(
        "{}",
        super::gate(
            "H1",
            "rotated: a refused capability ends with its epoch",
            "drivers running on",
            (1, 1),
            (usize::from(!pass), usize::from(!pass)),
            "= 0",
            pass
        )
    );
    Ok(pass)
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let mut held = paged_gate(dir)?;
    held &= opens_gate(dir)?;
    held &= rotated_gate(dir)?;
    let ([manifest, opened, closed, reopened], [landed, again], whole) = reopen(dir)?;
    println!(
        "H1 reopened field: {manifest}, {opened}, {closed}, {reopened}; first landing named the row {landed}, the second {again}, {whole} rows moved whole"
    );
    for (name, answer, expected) in [
        ("reopened field: lacked by the list", manifest, "pending"),
        ("reopened field: opened", opened, "readable"),
        ("reopened field: closed", closed, "readable"),
        ("reopened field: opened again", reopened, "readable"),
    ] {
        let pass = answer == expected;
        println!(
            "{}",
            super::gate(
                "H1",
                name,
                &format!("store read ({answer})"),
                (1, 1),
                (u8::from(pass), u8::from(pass)),
                &format!("= {expected}"),
                pass
            )
        );
        held &= pass;
    }
    println!(
        "{}",
        super::gate(
            "H1",
            "reopened field: its row answered",
            "turns naming the row",
            (1, 1),
            (u8::from(landed), u8::from(landed)),
            ">= 1",
            landed
        )
    );
    held &= landed;
    println!(
        "{}",
        super::gate(
            "H1",
            "reopened field: the page held again names no row",
            "turns naming the row",
            (1, 1),
            (u8::from(again), u8::from(again)),
            "= 0",
            !again
        )
    );
    held &= !again;
    held &= starts(dir, whole)?;
    held &= landings(dir)?;
    held &= relocated(dir)?;
    Ok(held)
}

fn relocated(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let (ended, manifest) = moved(dir)?;
    let closed = matches!(ended, Some(Ok(())));
    for (name, unit, shown, expected, pass) in [
        (
            "moved store: field a manifest before",
            "store read pending",
            u8::from(manifest == "pending"),
            "= 1",
            manifest == "pending",
        ),
        (
            "moved store: session ends closed",
            "failed ends",
            u8::from(!closed),
            "= 0",
            closed,
        ),
    ] {
        if let (false, Some(Err(why))) = (pass, &ended) {
            println!("{name}: the driver ended: {why}");
        }
        println!(
            "{}",
            super::gate("H3", name, unit, (1, 1), (shown, shown), expected, pass)
        );
        held &= pass;
    }
    Ok(held)
}

fn starts(dir: &Path, reopened: usize) -> Result<bool, String> {
    let mut held = reopened == 0;
    println!(
        "{}",
        super::gate(
            "H1",
            "reopened field: its row not moved whole",
            "rows moved whole",
            (1, 1),
            (reopened, reopened),
            "= 0",
            held
        )
    );
    let (moved, by_field) = started(dir)?;
    println!("H5 started field: sealed, {moved} whole, {by_field} by the field");
    let pass = moved >= 1;
    println!(
        "{}",
        super::gate(
            "H5",
            "started field: sealed, row moved whole",
            "rows moved whole",
            (1, 1),
            (moved, moved),
            ">= 1",
            pass
        )
    );
    held &= pass;
    Ok(held)
}

fn landings(dir: &Path) -> Result<bool, String> {
    let n = 64;
    let mut held = true;
    for optional in [false, true] {
        let ([small, small_again], [large, large_again]) =
            (landed(dir, n, optional)?, landed(dir, 10 * n, optional)?);
        let field = if optional { "optional" } else { "required" };
        for (turn, (ops, whole), (ops_m, whole_m)) in [
            ("landing", small, large),
            ("carried again", small_again, large_again),
        ] {
            println!(
                "H6 {field} {turn}: {ops} and {ops_m} store operations, {whole} and {whole_m} rows moved whole"
            );
        }
        let pass = small_again.1 == 0 && large_again.1 == 0;
        println!(
            "{}",
            super::gate(
                "H6",
                &format!("{field} field carried again: rows moved whole"),
                "rows moved whole",
                (n as u64, 10 * n as u64),
                (small_again.1, large_again.1),
                "= 0",
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}
